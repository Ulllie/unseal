//! The one window of Unseal (`ui/setup.slint`): puts a `Screen` into it and reports its buttons to `flow`.
use std::time::Duration;

use slint::{winit_030::WinitWindowAccessor, CloseRequestResponse, ComponentHandle, LogicalSize};
use unseal_core::{ApproverKind, PhoneKind};

use super::{
    choice::{ChoiceView, Sensor},
    flow::{chosen, clicked},
    on_main,
    qr_image::qr_image,
    screen::{Action, Screen},
    Ui,
};
use crate::os;

slint::include_modules!();

const SENSOR_INTERVAL: Duration = Duration::from_millis(1500);

/// Must be the first use of Slint: it decides how windows are made.
pub(super) fn create() -> Result<SetupWindow, slint::PlatformError> {
    let backend = slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into());
    #[cfg(target_os = "macos")]
    let backend = backend.with_winit_event_loop_builder({
        use slint::winit_030::winit::{event_loop::EventLoop, platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS}};
        let mut b = EventLoop::with_user_event();
        // only an icon in the menu bar, none in the Dock
        b.with_activation_policy(ActivationPolicy::Accessory).with_activate_ignoring_other_apps(false);
        b
    });
    backend.select()?;
    let w = SetupWindow::new()?;
    w.set_still(os::reduce_motion());
    w.on_primary(|| press(true));
    w.on_secondary(|| press(false));
    w.on_select(|m| {
        on_main(move |ui| {
            if let Some(c) = &mut ui.choice {
                let before = c.selected;
                c.select(if m == Method::Phone { ApproverKind::Phone } else { ApproverKind::LocalBiometric });
                if c.selected != before {
                    ui.window.invoke_restart();
                }
                draw_choice(ui);
            }
        })
    });
    // closing the window is the same as its second button
    w.window().on_close_requested(|| {
        close();
        CloseRequestResponse::KeepWindowShown
    });
    Ok(w)
}

fn press(primary: bool) {
    on_main(move |ui| match &ui.choice {
        Some(c) => chosen(if primary { c.primary().1 } else { super::choice::Choice::Close }),
        None => clicked(primary),
    });
}

fn close() {
    on_main(|ui| match &ui.screen {
        Some(s) if !s.choice && s.secondary.is_none() => {
            // a message has only "Done"; while the system asks the owner there is nothing to close
            if s.primary.as_ref().is_some_and(|(_, a)| *a == Action::Close) {
                hide(ui);
            }
        }
        _ => press(false),
    });
}

pub(super) fn show(ui: &mut Ui, screen: Screen) {
    let w = &ui.window;
    w.set_choice(screen.choice);
    if screen.choice {
        ui.choice = Some(ChoiceView::new(&ui.agent.storage));
        ui.sensor.start(slint::TimerMode::Repeated, SENSOR_INTERVAL, || {
            on_main(|ui| {
                let now = Sensor::read(&ui.agent.storage);
                if let Some(c) = ui.choice.as_mut().filter(|c| c.sensor != now) {
                    c.sensor = now;
                    draw_choice(ui);
                }
            })
        });
        w.invoke_restart();
        draw_choice(ui);
    } else {
        ui.choice = None;
        ui.sensor.stop();
        let code = matches!(screen.primary, Some((_, Action::ConfirmPairing(_))));
        let label = |b: &Option<(&'static str, Action)>| b.as_ref().map_or("", |(l, _)| *l).into();
        w.set_heading(screen.title.as_str().into());
        w.set_message(screen.body.as_str().into());
        w.set_code(code);
        w.set_has_qr(screen.qr.is_some());
        w.set_qr(screen.qr.as_deref().map(qr_image).unwrap_or_default());
        w.set_primary_label(label(&screen.primary));
        w.set_secondary_label(label(&screen.secondary));
        w.set_return_confirms(screen.focus && !code && !matches!(screen.primary, Some((_, Action::TurnOff))));
    }
    place(ui, screen.focus);
    ui.screen = Some(screen);
}

/// Gives the window the size of its contents and brings it up.
fn place(ui: &Ui, focus: bool) {
    let (w, first) = (&ui.window, ui.screen.is_none());
    let size = LogicalSize::new(w.get_content_width(), w.get_content_height());
    if let Err(e) = w.show() {
        tracing::error!(error = %e, "the window cannot be shown");
        return;
    }
    w.window().set_size(size);
    w.window().with_winit_window(|win| {
        use slint::winit_030::winit::dpi::{LogicalPosition, PhysicalPosition};
        let Some(m) = win.current_monitor().or_else(|| win.primary_monitor()) else { return };
        let scale = m.scale_factor();
        if first {
            let (at, screen) = (m.position(), m.size());
            let x = at.x + (screen.width as i32 - (size.width as f64 * scale) as i32) / 2;
            let y = at.y + (screen.height as i32 - (size.height as f64 * scale) as i32) / 3;
            win.set_outer_position(PhysicalPosition::new(x, y));
        } else if let Ok(p) = win.outer_position() {
            // the top centre stays where it is
            let p: LogicalPosition<f64> = p.to_logical(scale);
            let old: f64 = win.inner_size().to_logical::<f64>(scale).width;
            win.set_outer_position(LogicalPosition::new(p.x + (old - size.width as f64) / 2.0, p.y));
        }
        if focus {
            win.focus_window();
        }
    });
}

pub(super) fn draw_choice(ui: &Ui) {
    let (w, Some(c)) = (&ui.window, &ui.choice) else { return };
    let card = |(title, detail, badge): (String, String, &str), enabled| MethodCard { title: title.into(), detail: detail.into(), badge: badge.into(), enabled };
    let (label, _, enabled) = c.primary();
    w.set_biometrics(card(c.biometrics_card(), c.can_select_biometrics()));
    w.set_phone(card(c.phone_card(), true));
    w.set_selected(if c.selected == ApproverKind::Phone { Method::Phone } else { Method::Biometrics });
    w.set_android(c.phone == Some(PhoneKind::Android));
    w.set_note(c.note().into());
    w.set_primary_label(label.into());
    w.set_primary_enabled(enabled);
    w.set_secondary_label(c.close_label().into());
}

pub(super) fn hide(ui: &mut Ui) {
    ui.screen = None;
    ui.choice = None;
    ui.sensor.stop();
    // the choice would go on moving
    ui.window.set_choice(false);
    ui.window.set_qr(Default::default());
    let _ = ui.window.hide();
}
