//! The one window of Unseal: puts a `Screen` on the panel and reports its buttons to `flow`.
use objc2::{define_class, msg_send, rc::Retained, runtime::NSObject, sel, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBackingStoreType, NSButton, NSFont, NSImage, NSImageView, NSPanel, NSTextField, NSView, NSWindowStyleMask};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};

use super::{
    choose_method,
    flow::clicked,
    qr_image::{qr_png, LOGO, LOGO_TILE, QR_LOGO},
    screen::{Action, Screen},
    Ui,
};

const WIDTH: f64 = 380.0;
const MARGIN: f64 = 24.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn text(s: &str, font: &NSFont, mtm: MainThreadMarker) -> (Retained<NSTextField>, f64) {
    let l = NSTextField::wrappingLabelWithString(&NSString::from_str(s), mtm);
    l.setFont(Some(font));
    l.setSelectable(false);
    let h = l.sizeThatFits(NSSize::new(WIDTH - 2.0 * MARGIN, 10_000.0)).height.ceil();
    (l, h)
}

fn picture(png: &[u8], frame: NSRect, mtm: MainThreadMarker) -> Retained<NSImageView> {
    let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), frame);
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png));
    if let Some(i) = &image {
        i.setSize(frame.size);
    }
    view.setImage(image.as_deref());
    view
}

pub(super) fn show(ui: &mut Ui, screen: Screen) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let content = if screen.choice { choose_method::view(&ui.agent.storage, mtm) } else { layout(ui, &screen, mtm) };
    let size = content.frame().size;

    let panel = ui.panel.get_or_insert_with(|| {
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::NonactivatingPanel;
        let p = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), rect(0.0, 0.0, size.width, size.height), style, NSBackingStoreType::Buffered, false);
        unsafe { p.setReleasedWhenClosed(false) };
        p.setTitle(&NSString::from_str("Unseal"));
        // stay visible while the user works in the browser
        p.setFloatingPanel(true);
        p.setHidesOnDeactivate(false);
        p
    });
    let frame = panel.frame();
    let top_center = NSPoint::new(frame.origin.x + frame.size.width / 2.0, frame.origin.y + frame.size.height);
    panel.setContentSize(size);
    panel.setContentView(Some(&content));
    if panel.isVisible() {
        panel.setFrameTopLeftPoint(NSPoint::new(top_center.x - panel.frame().size.width / 2.0, top_center.y));
    } else {
        panel.center();
    }
    if screen.focus {
        panel.makeKeyAndOrderFront(None);
    } else {
        panel.orderFrontRegardless();
    }
    ui.screen = Some(screen);
}

/// Title, text, optional QR and buttons.
fn layout(ui: &Ui, screen: &Screen, mtm: MainThreadMarker) -> Retained<NSView> {
    let (inner, buttons) = (WIDTH - 2.0 * MARGIN, 32.0);
    let code = matches!(screen.primary, Some((_, Action::ConfirmPairing(_))));
    let turn_off = matches!(screen.primary, Some((_, Action::TurnOff)));
    let (title, title_h) = text(&screen.title, &NSFont::boldSystemFontOfSize(if code { 34.0 } else { 17.0 }), mtm);
    let (body, body_h) = text(&screen.body, &NSFont::systemFontOfSize(13.0), mtm);
    let qr_h = if screen.qr.is_some() { inner + 16.0 } else { 0.0 };
    let height = MARGIN + title_h + 8.0 + body_h + 16.0 + qr_h + buttons + 20.0;

    // laid out from the top; AppKit's origin is at the bottom
    let content = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, height));
    let mut y = height - MARGIN - title_h;
    title.setFrame(rect(MARGIN, y, inner, title_h));
    y -= 8.0 + body_h;
    body.setFrame(rect(MARGIN, y, inner, body_h));
    content.addSubview(&title);
    content.addSubview(&body);
    if let Some(qr) = &screen.qr {
        y -= 16.0 + inner;
        let logo = inner * QR_LOGO / LOGO_TILE;
        let inset = (inner - logo) / 2.0;
        content.addSubview(&picture(&qr_png(qr), rect(MARGIN, y, inner, inner), mtm));
        content.addSubview(&picture(LOGO, rect(MARGIN + inset, y + inset, logo, logo), mtm));
    }
    let mut right = WIDTH - MARGIN;
    for (button, selector) in [(&screen.primary, sel!(primary:)), (&screen.secondary, sel!(secondary:))] {
        let Some((label, _)) = button else { continue };
        // SAFETY: the target lives as long as `Ui` and implements both selectors.
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(label), Some(&ui.target), Some(selector), mtm) };
        // Return only confirms in windows the user opened: an unexpected window must not catch typing.
        if selector == sel!(primary:) && screen.focus && !code && !turn_off {
            b.setKeyEquivalent(&NSString::from_str("\r"));
        }
        let w = b.fittingSize().width.max(96.0);
        right -= w;
        b.setFrame(rect(right, 16.0, w, buttons));
        right -= 8.0;
        content.addSubview(&b);
    }
    content
}

pub(super) fn hide(ui: &mut Ui) {
    ui.screen = None;
    if let Some(p) = &ui.panel {
        p.orderOut(None);
        // stops the animation and its timers
        p.setContentView(None);
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class has no ivars and no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "UnsealButtonTarget"]
    pub(super) struct ButtonTarget;

    impl ButtonTarget {
        #[unsafe(method(primary:))]
        fn primary(&self, _sender: &NSButton) {
            clicked(true);
        }
        #[unsafe(method(secondary:))]
        fn secondary(&self, _sender: &NSButton) {
            clicked(false);
        }
    }
);

impl ButtonTarget {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}
