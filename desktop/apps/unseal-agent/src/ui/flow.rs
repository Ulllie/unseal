//! What happens when a button is pressed: pairing a phone, changing the way to unlock, connecting an account.
use unseal_core::{ApproverKind, NewHolder};
use unseal_phone::PairingEvent;
use unseal_platform::words::BIOMETRICS;

use super::{
    choice::Choice,
    on_main, refresh,
    screen::{capitalized, Action, Screen},
    window::{self, show},
    Ui,
};
use crate::browsers;

/// Deferred to the next main-loop turn: the action may rebuild the window that owns the button.
pub(super) fn clicked(primary: bool) {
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
                window::hide(ui);
            }
            Action::Connect(user) => {
                window::hide(ui);
                let a = ui.agent.clone();
                ui.rt.spawn(async move {
                    let result = a.coordinator.accept_offer(&user).await;
                    on_main(move |ui| match result {
                        _ if ui.pairing => {}
                        Ok(()) => show(ui, Screen::connected(&ui.agent)),
                        Err(e) => show(ui, Screen::new("Could not connect the account", format!("{}.\nLock and unlock the extension to try again.", capitalized(&e)))),
                    });
                });
            }
            Action::ConnectBrowsers => match browsers::connect() {
                Ok(()) => show_guide(ui),
                Err(e) => show(ui, Screen::new("Could not connect the browsers", e)),
            },
            Action::NotNow(user) => {
                ui.agent.coordinator.decline_offer(&user);
                window::hide(ui);
            }
            Action::TurnOff => {
                let result = ui.agent.turn_off();
                ui.status.set_text(refresh(&ui.agent));
                match result {
                    Ok(()) => window::hide(ui),
                    Err(e) => show(ui, Screen::new("Could not turn off completely", e)),
                }
            }
            Action::Close => {
                window::hide(ui);
            }
        }
    });
}

fn end_pairing(ui: &mut Ui) {
    ui.pairing = false;
    ui.change.set_enabled(true);
}

/// Answer from the choice window. Deferred like `clicked`.
pub(super) fn chosen(choice: Choice) {
    on_main(move |ui| {
        if !ui.screen.as_ref().is_some_and(|s| s.choice) {
            return;
        }
        let biometrics = match choice {
            Choice::Close => return window::hide(ui),
            Choice::PairPhone => return pair_phone(ui),
            Choice::Biometrics => true,
            Choice::PairedPhone => false,
        };
        if ui.pairing {
            return;
        }
        begin_change(ui);
        let what = if biometrics { BIOMETRICS.to_string() } else { ui.agent.phone_name() };
        let by_owner = !ui.agent.coordinator.asks_present_holder(&if biometrics { NewHolder::Biometrics } else { NewHolder::PairedPhone });
        show(ui, Screen::approving(&ui.agent, &what, by_owner));
        let a = ui.agent.clone();
        ui.rt.spawn(async move {
            let result = if biometrics { a.choose_biometrics().await } else { a.choose_paired_phone().await };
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
    if ui.agent.storage.vault_list().is_empty() {
        show_guide(ui);
    } else {
        show(ui, Screen::switched(&ui.agent));
    }
}

/// What is left to do after the choice: the browsers have to know Unseal, then the extension has to be unlocked.
pub(super) fn show_guide(ui: &mut Ui) {
    if !browsers::connected() {
        return show(ui, Screen::browsers(browsers::foreign()));
    }
    let title = if !ui.agent.storage.vault_list().is_empty() {
        "Connect a Bitwarden account".to_string()
    } else if ui.agent.storage.method() == Some(ApproverKind::LocalBiometric) {
        format!("{BIOMETRICS} is on. Last step: connect Bitwarden")
    } else {
        format!("{} is paired. Last step: connect Bitwarden", ui.agent.phone_name())
    };
    show(ui, Screen::guide(&ui.agent, &title));
}

pub(super) fn show_choice(ui: &mut Ui) {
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
                PairingEvent::Approving { phone, by_owner } => {
                    on_main(move |ui| {
                        if ui.pairing {
                            show(ui, Screen::approving(&ui.agent, &phone, by_owner));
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

/// Ask about the waiting account, unless the window is busy with pairing.
pub(super) fn show_offer(ui: &mut Ui) {
    if ui.pairing {
        return;
    }
    if let Some(offer) = ui.agent.coordinator.pending_offer() {
        show(ui, Screen::offer(&ui.agent, &offer));
    }
}
