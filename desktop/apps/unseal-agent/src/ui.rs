//! Menu bar UI: NSStatusItem/NSMenu (tray-icon + muda) and one NSPanel for everything else. No WebView.
//! Setup walks through: choose Touch ID or iPhone -> (iPhone: QR -> compare codes) -> unlock the extension
//! -> agree to connect the account. Every step is answered by buttons in that window.
use std::{cell::RefCell, path::PathBuf, sync::Arc};

use dispatch2::DispatchQueue;
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use objc2::{define_class, msg_send, rc::Retained, runtime::NSObject, sel, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSButton, NSFont, NSImage, NSImageView, NSPanel, NSTextField, NSView, NSWindowStyleMask};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use unseal_core::{short_account, ApproverKind, NewOwner, OfferReason, PendingOffer, UnlockEvent};
use unseal_phone::PairingEvent;

use crate::{
    core::Agent,
    welcome::{self, Choice},
};

/// What a panel button does.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    /// With the code that was on the screen.
    ConfirmPairing(String),
    CancelPairing,
    CancelChange,
    Connect(String),
    NotNow(String),
    TurnOff,
    Close,
}

/// Contents of the setup window.
#[derive(Debug, Clone, PartialEq)]
struct Screen {
    /// Touch ID or iPhone: the whole window is `welcome::view`, the other fields are unused.
    choice: bool,
    /// The "unlock the extension" step: refreshed when a browser connects, replaced by the question.
    guide: bool,
    qr: Option<String>,
    title: String,
    body: String,
    primary: Option<(&'static str, Action)>,
    secondary: Option<(&'static str, Action)>,
    /// Take the keyboard focus. Off for windows the user did not ask for.
    focus: bool,
}

impl Screen {
    fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self { choice: false, guide: false, qr: None, title: title.into(), body: body.into(), primary: Some(("Done", Action::Close)), secondary: None, focus: true }
    }

    fn choice() -> Self {
        Self { choice: true, primary: None, ..Self::new("", "") }
    }

    fn switched(agent: &Agent) -> Self {
        let title = match agent.storage.method() {
            Some(ApproverKind::LocalBiometric) => "Touch ID is on".to_string(),
            _ => format!("{} is on", agent.phone_name()),
        };
        Self::new(title, "From now on only this unlocks Bitwarden here. The previous way no longer works.")
    }

    /// Shown while the present way to unlock, or the owner of this Mac, approves the change.
    fn approving(agent: &Agent, what: &str, on_mac: bool) -> Self {
        let how = match (!on_mac, agent.storage.method()) {
            (true, Some(ApproverKind::LocalBiometric)) => "Approve it with Touch ID, the way you unlock now.".to_string(),
            (true, Some(ApproverKind::Phone)) => format!("Open Unseal on {} and approve it there, the way you unlock now.", agent.phone_name()),
            _ => "Confirm with Touch ID or the password of this Mac.".to_string(),
        };
        // the system dialog has its own Cancel
        let secondary = (!on_mac).then_some(("Cancel", Action::CancelChange));
        Self { primary: None, secondary, ..Self::new(format!("Let {what} unlock Bitwarden?"), how) }
    }

    fn turn_off() -> Self {
        Self {
            primary: Some(("Turn off", Action::TurnOff)),
            secondary: Some(("Cancel", Action::Close)),
            ..Self::new("Turn off unlocking with Unseal?", "The saved keys on this Mac will be deleted and the iPhone will be disconnected. You can still unlock Bitwarden with your master password, and set Unseal up again at any time.")
        }
    }

    fn qr(data: String) -> Self {
        Self { qr: Some(data), primary: None, secondary: Some(("Cancel", Action::CancelPairing)), ..Self::new("Pair your iPhone", "Open Unseal on your iPhone, add a Mac and scan this code.") }
    }

    fn compare(phone: &str, sas: &str) -> Self {
        Self { primary: Some(("Codes match", Action::ConfirmPairing(sas.into()))), secondary: Some(("Cancel", Action::CancelPairing)), ..Self::new(sas, format!("Does {phone} show the same code?\nConfirm on the phone as well.")) }
    }

    fn guide(agent: &Agent, title: &str) -> Self {
        let browsers = agent.browsers().borrow().join(", ");
        let connection = if browsers.is_empty() { "Waiting for your browser\u{2026}".to_string() } else { format!("Connected to {browsers}. Waiting for the unlock\u{2026}") };
        let ready: Vec<String> = agent.storage.vault_list().iter().map(|u| short_account(u)).collect();
        let ready = if ready.is_empty() { String::new() } else { format!("\n\nAlready connected: {}.", ready.join(", ")) };
        let body = format!(
            "Unlock the Bitwarden extension with your master password. If it is already unlocked, just wait a few seconds. Unseal then asks before it connects the account.{ready}\n\n{connection}\n\nNothing happens? In the extension, open Settings \u{2192} Account security and turn on \u{201c}Synchronize unlock with desktop\u{201d}. Keep it on."
        );
        Self { guide: true, primary: None, secondary: Some(("Later", Action::Close)), ..Self::new(title, body) }
    }

    fn offer(agent: &Agent, o: &PendingOffer) -> Self {
        let touch = agent.storage.method() == Some(ApproverKind::LocalBiometric);
        let needs = if touch { "your fingerprint".to_string() } else { format!("{} and Face ID", agent.phone_name()) };
        let account = capitalized(&short_account(&o.user_id));
        let other = |was: &str, advice: &str| {
            format!("{account} in {}.\n\n{was} From now on it would take {needs}.\n\n{advice}", o.browser)
        };
        let (title, body, yes) = match &o.reason {
            OfferReason::New => ("Connect this Bitwarden account?", format!("{account} in {}.\n\nIts key will be stored encrypted on this Mac. Opening it will take {needs}.", o.browser), "Connect"),
            OfferReason::KeyChanged => (
                "Update the key of this account?",
                format!("{account} in {}.\n\nIts encryption key is not the one saved here, so Unseal can no longer unlock it. This is normal after you have changed the encryption key in Bitwarden.\n\nIf you did not, choose \u{201c}Not now\u{201d}.", o.browser),
                "Update",
            ),
            OfferReason::FingerprintsChanged => (
                "The fingerprints on this Mac have changed",
                other("It was connected with other fingerprints than the ones this Mac knows now.", "If you did not add or remove a fingerprint, choose \u{201c}Not now\u{201d} and check Touch ID in System Settings: anyone who knows the password of this Mac can add one."),
                "Allow",
            ),
            OfferReason::OtherOwner(old) => (
                "Change who can unlock this account?",
                other(&format!("Until now it was unlocked with {old}."), "If you did not change how you unlock or your iPhone, choose \u{201c}Not now\u{201d}."),
                "Change",
            ),
        };
        Self {
            primary: Some((yes, Action::Connect(o.user_id.clone()))),
            secondary: Some(("Not now", Action::NotNow(o.user_id.clone()))),
            focus: false,
            ..Self::new(title, body)
        }
    }

    fn fingerprints_changed() -> Self {
        Self { focus: false, ..Self::new("The fingerprints on this Mac have changed", "Touch ID can no longer open the saved key. Unlock Bitwarden with your master password; Unseal then asks whether the present fingerprints may unlock it.\n\nIf you did not add or remove a fingerprint, check Touch ID in System Settings: anyone who knows the password of this Mac can add one.") }
    }

    fn connected(method: Option<ApproverKind>) -> Self {
        let then = if method == Some(ApproverKind::LocalBiometric) { "touch the sensor" } else { "open Unseal on your iPhone" };
        Self { focus: false, ..Self::new("You\u{2019}re all set", format!("Next time Bitwarden is locked, choose \u{201c}Unlock with biometrics\u{201d} in the extension and {then}.")) }
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

struct Ui {
    _tray: TrayIcon,
    status: MenuItem,
    change: MenuItem,
    login: CheckMenuItem,
    agent: Arc<Agent>,
    rt: tokio::runtime::Handle,
    target: Retained<ButtonTarget>,
    panel: Option<Retained<NSPanel>>,
    screen: Option<Screen>,
    /// Pairing or another change is under way: nothing else may replace the window.
    pairing: bool,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class has no ivars and no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "UnsealButtonTarget"]
    struct ButtonTarget;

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
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// Deferred to the next main-loop turn: the action may rebuild the window that owns the button.
fn clicked(primary: bool) {
    on_main(move |ui| {
        let Some(s) = &ui.screen else { return };
        let Some((_, action)) = (if primary { &s.primary } else { &s.secondary }).clone() else { return };
        match action {
            Action::ConfirmPairing(sas) => {
                if !ui.agent.confirm_pairing(&sas) {
                    return; // the phone has just left: the failure is about to be shown
                }
                show(ui, Screen { primary: None, secondary: Some(("Cancel", Action::CancelPairing)), ..Screen::new("Almost there", "Confirm the code on your phone too.") });
            }
            Action::CancelPairing | Action::CancelChange => {
                ui.agent.withdraw();
                end_pairing(ui);
                hide_panel(ui);
            }
            Action::Connect(user) => {
                hide_panel(ui);
                let a = ui.agent.clone();
                ui.rt.spawn(async move {
                    let result = a.coordinator.accept_offer(&user).await;
                    on_main(move |ui| match result {
                        _ if ui.pairing => {}
                        Ok(()) => show(ui, Screen::connected(ui.agent.storage.method())),
                        Err(e) => show(ui, Screen::new("Could not connect the account", format!("{}.\nLock and unlock the extension to try again.", capitalized(&e)))),
                    });
                });
            }
            Action::NotNow(user) => {
                ui.agent.coordinator.decline_offer(&user);
                hide_panel(ui);
            }
            Action::TurnOff => {
                let result = ui.agent.turn_off();
                ui.status.set_text(refresh(&ui.agent));
                match result {
                    Ok(()) => hide_panel(ui),
                    Err(e) => show(ui, Screen::new("Could not turn off completely", e)),
                }
            }
            Action::Close => {
                hide_panel(ui);
            }
        }
    });
}

fn end_pairing(ui: &mut Ui) {
    ui.pairing = false;
    ui.change.set_enabled(true);
}

/// Answer from the choice window. Deferred like `clicked`.
pub fn chosen(choice: Choice) {
    on_main(move |ui| {
        if !ui.screen.as_ref().is_some_and(|s| s.choice) {
            return;
        }
        let touch = match choice {
            Choice::Close => return hide_panel(ui),
            Choice::PairPhone => return pair_phone(ui),
            Choice::TouchId => true,
            Choice::PairedPhone => false,
        };
        if ui.pairing {
            return;
        }
        begin_change(ui);
        let what = if touch { "Touch ID".to_string() } else { ui.agent.phone_name() };
        let on_mac = !ui.agent.coordinator.asks_present_holder(&if touch { NewOwner::TouchId } else { NewOwner::PairedPhone });
        show(ui, Screen::approving(&ui.agent, &what, on_mac));
        let a = ui.agent.clone();
        ui.rt.spawn(async move {
            let result = if touch { a.choose_touch_id().await } else { a.choose_paired_phone().await };
            on_main(move |ui| {
                let shown = ui.pairing; // off when the user pressed Cancel
                end_pairing(ui);
                ui.status.set_text(refresh(&ui.agent));
                match result {
                    Ok(()) => method_ready(ui),
                    Err(e) if shown => show(ui, Screen::new("Nothing has changed", format!("{}.", capitalized(&e)))),
                    Err(_) => {}
                }
            });
        });
    });
}

fn begin_change(ui: &mut Ui) {
    ui.pairing = true;
    ui.change.set_enabled(false);
}

/// The method is chosen and works: explain what is left to do.
fn method_ready(ui: &mut Ui) {
    ui.status.set_text(refresh(&ui.agent));
    let next = if !ui.agent.storage.vault_list().is_empty() {
        Screen::switched(&ui.agent)
    } else if ui.agent.storage.method() == Some(ApproverKind::LocalBiometric) {
        Screen::guide(&ui.agent, "Touch ID is on. Last step: connect Bitwarden")
    } else {
        Screen::guide(&ui.agent, &format!("{} is paired. Last step: connect Bitwarden", ui.agent.phone_name()))
    };
    show(ui, next);
}

fn show_choice(ui: &mut Ui) {
    if !ui.pairing {
        show(ui, Screen::choice());
    }
}

fn pair_phone(ui: &mut Ui) {
    if ui.pairing {
        return;
    }
    begin_change(ui);
    let a = ui.agent.clone();
    ui.rt.spawn(async move {
        let mut s = match a.start_pairing().await {
            Ok(s) => s,
            Err(e) => {
                on_main(move |ui| {
                    end_pairing(ui);
                    show(ui, Screen::new("Cannot start pairing", e));
                });
                return;
            }
        };
        let qr = s.qr.clone();
        on_main(move |ui| show(ui, Screen::qr(qr)));
        while let Some(ev) = s.events.recv().await {
            // `pairing` is already off when the user pressed Cancel
            match ev {
                PairingEvent::SasReady { sas, phone_name } => {
                    on_main(move |ui| {
                        if ui.pairing {
                            show(ui, Screen::compare(&phone_name, &sas));
                        }
                    });
                    continue;
                }
                PairingEvent::Approving { phone_name, on_mac } => {
                    on_main(move |ui| {
                        if ui.pairing {
                            let what = format!("iPhone \u{201c}{phone_name}\u{201d}");
                            show(ui, Screen::approving(&ui.agent, &what, on_mac));
                        }
                    });
                    continue;
                }
                PairingEvent::Paired { .. } => {
                    on_main(|ui| {
                        end_pairing(ui);
                        method_ready(ui);
                    });
                }
                PairingEvent::Failed(e) => on_main(move |ui| {
                    if ui.pairing {
                        end_pairing(ui);
                        show(ui, Screen::new("Pairing failed", capitalized(&e)));
                    }
                }),
                PairingEvent::Expired => on_main(|ui| {
                    if ui.pairing {
                        end_pairing(ui);
                        show(ui, Screen::new("The code has expired", "Choose \u{201c}Choose how to unlock\u{201d} in the Unseal menu to get a new one."));
                    }
                }),
            }
            break;
        }
    });
}

thread_local! { static UI: RefCell<Option<Ui>> = const { RefCell::new(None) }; }

fn on_main(f: impl FnOnce(&mut Ui) + Send + 'static) {
    DispatchQueue::main().exec_async(move || UI.with(|u| {
        if let Some(ui) = u.borrow_mut().as_mut() {
            f(ui)
        }
    }));
}

/// The Unseal mark as a template image; generated by `packaging/icon/make-icons.swift`.
fn icon() -> Icon {
    let mut reader = png::Decoder::new(include_bytes!("../../../packaging/icon/tray.png").as_slice()).read_info().expect("tray icon");
    let mut px = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut px).expect("tray icon");
    Icon::from_rgba(px, info.width, info.height).expect("tray icon")
}

static LOGO: &[u8] = include_bytes!("../../../packaging/icon/logo.png");
/// Width of the logo's dark tile relative to the whole code, and the tile's share of `logo.png`.
const QR_LOGO: f64 = 0.19;
const LOGO_TILE: f64 = 824.0 / 1024.0;

/// Signed distance from `(x, y)` to a rounded square centred at the origin (negative inside).
fn rounded_square(x: f32, y: f32, half: f32, radius: f32) -> f32 {
    let (qx, qy) = (x.abs() - half + radius, y.abs() - half + radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// Pairing QR drawn with round dots and soft corner markers on a white rounded card. The centre is left
/// empty for the logo: it hides about 5 % of the modules, error correction M restores up to 15 %.
fn qr_png(data: &str) -> Vec<u8> {
    let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::M).expect("qr");
    let w = code.width() as i32;
    let colors = code.to_colors();
    let (scale, quiet) = (12i32, 3i32);
    let full = w + 2 * quiet;
    let size = full * scale;
    let mid = w as f32 / 2.0;
    let clear = full as f32 * QR_LOGO as f32 / 2.0 + 0.8;
    let in_finder = |x: i32, y: i32| (x < 7 && y < 7) || (x >= w - 7 && y < 7) || (x < 7 && y >= w - 7);

    // distance to the nearest dark shape, in modules
    let distance = |px: f32, py: f32| -> f32 {
        let (x, y) = (px.floor() as i32, py.floor() as i32);
        if x < 0 || y < 0 || x >= w || y >= w {
            return 1.0;
        }
        if in_finder(x, y) {
            let centre = |v: i32| if v < 7 { 3.5 } else { w as f32 - 3.5 };
            let (dx, dy) = (px - centre(x), py - centre(y));
            let ring = rounded_square(dx, dy, 3.5, 2.3).max(-rounded_square(dx, dy, 2.5, 1.5));
            return ring.min(rounded_square(dx, dy, 1.5, 1.0));
        }
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        if colors[(y * w + x) as usize] != qrcode::Color::Dark || rounded_square(cx - mid, cy - mid, clear, 2.0) < 0.0 {
            return 1.0;
        }
        (px - cx).hypot(py - cy) - 0.44
    };
    let coverage = |modules: f32| (0.5 - modules * scale as f32).clamp(0.0, 1.0);

    let mut img = Vec::with_capacity((size * size * 2) as usize);
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f32 + 0.5) / scale as f32, (py as f32 + 0.5) / scale as f32);
            let card = rounded_square(x - full as f32 / 2.0, y - full as f32 / 2.0, full as f32 / 2.0, 3.0);
            let dark = coverage(distance(x - quiet as f32, y - quiet as f32));
            img.push((255.0 - 245.0 * dark).round() as u8);
            img.push((255.0 * coverage(card)).round() as u8);
        }
    }
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, size as u32, size as u32);
    enc.set_color(png::ColorType::GrayscaleAlpha);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&img).unwrap();
    out
}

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

fn show(ui: &mut Ui, screen: Screen) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let content = if screen.choice { welcome::view(&ui.agent.storage, mtm) } else { layout(ui, &screen, mtm) };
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

fn hide_panel(ui: &mut Ui) {
    ui.screen = None;
    if let Some(p) = &ui.panel {
        p.orderOut(None);
        // stops the animation and its timers
        p.setContentView(None);
    }
}

/// Ask about the waiting account, unless the window is busy with pairing.
fn show_offer(ui: &mut Ui) {
    if ui.pairing {
        return;
    }
    if let Some(offer) = ui.agent.coordinator.pending_offer() {
        show(ui, Screen::offer(&ui.agent, &offer));
    }
}

fn launch_agent_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/LaunchAgents/com.unseal.desktop.plist")
}

fn set_login_item(on: bool) {
    let p = launch_agent_path();
    if on {
        let exe = std::env::current_exe().unwrap_or_default();
        let plist = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.unseal.desktop</string><key>ProgramArguments</key><array><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>\n", exe.display());
        let _ = std::fs::write(&p, plist);
    } else {
        let _ = std::fs::remove_file(&p);
    }
}

fn refresh(agent: &Agent) -> String {
    format!("Unseal: {}", agent.status_line())
}

pub fn run(agent: Arc<Agent>, rt: tokio::runtime::Handle) {
    let mtm = MainThreadMarker::new().expect("UI must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let menu = Menu::new();
    let status = MenuItem::new(refresh(&agent), false, None);
    let change = MenuItem::new("Choose how to unlock...", true, None);
    let connect = MenuItem::new("Connect a Bitwarden account...", true, None);
    let off = MenuItem::new("Turn off...", true, None);
    let login = CheckMenuItem::new("Launch at login", true, launch_agent_path().exists(), None);
    let about = MenuItem::new("About Unseal", true, None);
    let quit = MenuItem::new("Quit Unseal", true, None);
    let _ = menu.append_items(&[&status, &PredefinedMenuItem::separator(), &change, &connect, &off, &PredefinedMenuItem::separator(), &login, &about, &quit]);
    let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_icon(icon()).with_icon_as_template(true).with_tooltip("Unseal").build().expect("tray");

    let ids = (change.id().clone(), connect.id().clone(), off.id().clone(), login.id().clone(), about.id().clone(), quit.id().clone());
    UI.with(|u| *u.borrow_mut() = Some(Ui { _tray: tray, status, change, login, agent: agent.clone(), rt: rt.clone(), target: ButtonTarget::new(mtm), panel: None, screen: None, pairing: false }));

    // status line follows coordinator events (no timers in idle)
    {
        let a = agent.clone();
        let mut ev = agent.coordinator.events();
        rt.spawn(async move {
            loop {
                let e = match ev.recv().await {
                    Ok(e) => e,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                let extra = match &e {
                    UnlockEvent::Waiting { browser, by, .. } => format!(" | waiting for {} ({browser})", if *by == ApproverKind::Phone { "phone" } else { "Touch ID" }),
                    _ => String::new(),
                };
                let line = format!("{}{extra}", refresh(&a));
                on_main(move |ui| {
                    ui.status.set_text(line);
                    match e {
                        UnlockEvent::KeyOffered { .. } => show_offer(ui),
                        UnlockEvent::FingerprintsChanged { .. } if !ui.pairing => show(ui, Screen::fingerprints_changed()),
                        _ => {}
                    }
                });
            }
        });
    }
    // the guide tells whether the extension has reached us
    {
        let mut browsers = agent.browsers();
        rt.spawn(async move {
            while browsers.changed().await.is_ok() {
                on_main(|ui| {
                    if let Some(s) = ui.screen.clone().filter(|s| s.guide) {
                        let next = Screen { focus: false, ..Screen::guide(&ui.agent, &s.title) };
                        if next.body != s.body {
                            show(ui, next);
                        }
                    }
                });
            }
        });
    }

    let a = agent.clone();
    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        let id = ev.id;
        if id == ids.0 {
            on_main(show_choice);
        } else if id == ids.1 {
            on_main(|ui| {
                if ui.pairing {
                    return;
                }
                if ui.agent.storage.method().is_none() {
                    show_choice(ui);
                } else if ui.agent.coordinator.pending_offer().is_some() {
                    show_offer(ui);
                } else {
                    // ask again about accounts that got a "Not now"
                    ui.agent.coordinator.reset_offers();
                    ui.status.set_text(refresh(&ui.agent));
                    show(ui, Screen::guide(&ui.agent, "Connect a Bitwarden account"));
                }
            });
        } else if id == ids.2 {
            on_main(|ui| {
                if !ui.pairing {
                    show(ui, Screen::turn_off());
                }
            });
        } else if id == ids.3 {
            let on = !launch_agent_path().exists();
            set_login_item(on);
            on_main(move |ui| ui.login.set_checked(on));
        } else if id == ids.4 {
            let text = a.about();
            on_main(move |ui| {
                if !ui.pairing {
                    show(ui, Screen::new("About Unseal", text));
                }
            });
        } else if id == ids.5 {
            std::process::exit(0);
        }
    }));
    // first run: nothing works until the user chooses, so ask right away (without taking the keyboard)
    if agent.storage.method().is_none() {
        on_main(|ui| show(ui, Screen { focus: false, ..Screen::choice() }));
    }

    app.run();
}
