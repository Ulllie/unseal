//! DEV ONLY: `--ui-shots DIR` writes every screen as a picture, to look at them without going through the set-up.
use std::{path::PathBuf, sync::Arc, time::Duration};

use slint::ComponentHandle;
use unseal_core::ApproverKind;
use unseal_platform::BiometricState;

use super::{
    choice::{ChoiceView, Sensor},
    on_main,
    screen::Screen,
    start,
    window::{self, draw_choice, show, SetupWindow},
};
use crate::agent::Agent;

fn save(w: &SetupWindow, path: PathBuf) {
    let shot = w.window().take_snapshot().expect("snapshot");
    let mut enc = png::Encoder::new(std::fs::File::create(path).expect("file"), shot.width(), shot.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(shot.as_bytes()).unwrap();
}

pub fn shots(agent: Arc<Agent>, rt: tokio::runtime::Handle, dir: PathBuf) {
    std::fs::create_dir_all(&dir).expect("folder");
    let w = window::create().expect("window");
    let a = agent.clone();
    slint::Timer::single_shot(Duration::ZERO, move || start(agent, rt, w));
    let screens: Vec<(&str, Screen)> = vec![
        ("qr", Screen::qr("unseal://pair/v1?d=".to_string() + &"Ab3".repeat(90))),
        ("compare", Screen::compare("iPhone \u{201c}Anna\u{2019}s iPhone\u{201d}", "123 456")),
        ("approving", Screen::approving(&a, "iPhone \u{201c}Anna\u{2019}s iPhone\u{201d}", true)),
        ("browsers", Screen::browsers(true)),
        ("guide", Screen::guide(&a, "iPhone \u{201c}Anna\u{2019}s iPhone\u{201d} is paired. Last step: connect Bitwarden")),
        ("turn-off", Screen::turn_off()),
        ("connected", Screen::connected(&a)),
    ];
    let ready = Sensor::Found(BiometricState::Ready);
    let choices = [("choice-development", Sensor::InDevelopment, ApproverKind::Phone), ("choice-phone", ready, ApproverKind::Phone), ("choice-biometrics", ready, ApproverKind::LocalBiometric)];
    std::thread::spawn(move || {
        let step = |f: Box<dyn FnOnce(&mut super::Ui) + Send>| {
            on_main(f);
            std::thread::sleep(Duration::from_millis(250));
        };
        std::thread::sleep(Duration::from_millis(500));
        for (name, sensor, selected) in choices {
            for moment in [0.8f32, 1.7, 2.4, 3.0, 4.5] {
                let file = dir.join(format!("{name}-{moment}.png"));
                step(Box::new(move |ui| {
                    show(ui, Screen::choice());
                    ui.sensor.stop();
                    ui.choice = Some(ChoiceView { selected, current: None, phone: None, sensor });
                    ui.window.set_moment(moment);
                    draw_choice(ui);
                }));
                step(Box::new(move |ui| save(&ui.window, file)));
            }
        }
        for (name, screen) in screens {
            let file = dir.join(format!("{name}.png"));
            step(Box::new(move |ui| show(ui, screen)));
            step(Box::new(move |ui| save(&ui.window, file)));
        }
        std::process::exit(0);
    });
    slint::run_event_loop_until_quit().expect("event loop");
}
