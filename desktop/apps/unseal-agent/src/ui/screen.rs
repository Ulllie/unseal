//! What the setup window says: one `Screen` per step, with the texts and what its buttons do. No AppKit here.
use unseal_core::{short_account, ApproverKind, OfferReason, PendingOffer};

use crate::agent::Agent;

/// What a panel button does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Action {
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
pub(super) struct Screen {
    /// Touch ID or phone: the whole window is `choose_method::view`, the other fields are unused.
    pub(super) choice: bool,
    /// The "unlock the extension" step: refreshed when a browser connects, replaced by the question.
    pub(super) guide: bool,
    pub(super) qr: Option<String>,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) primary: Option<(&'static str, Action)>,
    pub(super) secondary: Option<(&'static str, Action)>,
    /// Take the keyboard focus. Off for windows the user did not ask for.
    pub(super) focus: bool,
}

impl Screen {
    pub(super) fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self { choice: false, guide: false, qr: None, title: title.into(), body: body.into(), primary: Some(("Done", Action::Close)), secondary: None, focus: true }
    }

    pub(super) fn choice() -> Self {
        Self { choice: true, primary: None, ..Self::new("", "") }
    }

    pub(super) fn switched(agent: &Agent) -> Self {
        let title = match agent.storage.method() {
            Some(ApproverKind::LocalBiometric) => "Touch ID is on".to_string(),
            _ => format!("{} is on", agent.phone_name()),
        };
        Self::new(title, "From now on only this unlocks Bitwarden here. The previous way no longer works.")
    }

    /// Shown while the present way to unlock, or the owner of this Mac, approves the change.
    pub(super) fn approving(agent: &Agent, what: &str, on_mac: bool) -> Self {
        let how = match (!on_mac, agent.storage.method()) {
            (true, Some(ApproverKind::LocalBiometric)) => "Approve it with Touch ID, the way you unlock now.".to_string(),
            (true, Some(ApproverKind::Phone)) => format!("Open Unseal on {} and approve it there, the way you unlock now.", agent.phone_name()),
            _ => "Confirm with Touch ID or the password of this Mac.".to_string(),
        };
        // the system dialog has its own Cancel
        let secondary = (!on_mac).then_some(("Cancel", Action::CancelChange));
        Self { primary: None, secondary, ..Self::new(format!("Let {what} unlock Bitwarden?"), how) }
    }

    pub(super) fn turn_off() -> Self {
        Self {
            primary: Some(("Turn off", Action::TurnOff)),
            secondary: Some(("Cancel", Action::Close)),
            ..Self::new("Turn off unlocking with Unseal?", "The saved keys on this Mac will be deleted and the phone will be disconnected. You can still unlock Bitwarden with your master password, and set Unseal up again at any time.")
        }
    }

    pub(super) fn qr(data: String) -> Self {
        Self { qr: Some(data), primary: None, secondary: Some(("Cancel", Action::CancelPairing)), ..Self::new("Pair your phone", "Open Unseal on your phone, add a Mac and scan this code.") }
    }

    pub(super) fn compare(phone: &str, sas: &str) -> Self {
        Self { primary: Some(("Codes match", Action::ConfirmPairing(sas.into()))), secondary: Some(("Cancel", Action::CancelPairing)), ..Self::new(sas, format!("Does {phone} show the same code?\nConfirm on the phone as well.")) }
    }

    pub(super) fn guide(agent: &Agent, title: &str) -> Self {
        let browsers = agent.browsers().borrow().join(", ");
        let connection = if browsers.is_empty() { "Waiting for your browser\u{2026}".to_string() } else { format!("Connected to {browsers}. Waiting for the unlock\u{2026}") };
        let ready: Vec<String> = agent.storage.vault_list().iter().map(|u| short_account(u)).collect();
        let ready = if ready.is_empty() { String::new() } else { format!("\n\nAlready connected: {}.", ready.join(", ")) };
        let body = format!(
            "Unlock the Bitwarden extension with your master password. If it is already unlocked, just wait a few seconds. Unseal then asks before it connects the account.{ready}\n\n{connection}\n\nNothing happens? In the extension, open Settings \u{2192} Account security and turn on \u{201c}Synchronize unlock with desktop\u{201d}. Keep it on."
        );
        Self { guide: true, primary: None, secondary: Some(("Later", Action::Close)), ..Self::new(title, body) }
    }

    pub(super) fn offer(agent: &Agent, o: &PendingOffer) -> Self {
        let touch = agent.storage.method() == Some(ApproverKind::LocalBiometric);
        let needs = if touch { "your fingerprint".to_string() } else { format!("{} and {}", agent.phone_name(), agent.phone_kind().biometrics()) };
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
            OfferReason::OtherHolder(old) => (
                "Change who can unlock this account?",
                other(&format!("Until now it was unlocked with {old}."), "If you did not change how you unlock or your phone, choose \u{201c}Not now\u{201d}."),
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

    pub(super) fn fingerprints_changed() -> Self {
        Self { focus: false, ..Self::new("The fingerprints on this Mac have changed", "Touch ID can no longer open the saved key. Unlock Bitwarden with your master password; Unseal then asks whether the present fingerprints may unlock it.\n\nIf you did not add or remove a fingerprint, check Touch ID in System Settings: anyone who knows the password of this Mac can add one.") }
    }

    pub(super) fn connected(agent: &Agent) -> Self {
        let touch = agent.storage.method() == Some(ApproverKind::LocalBiometric);
        let then = if touch { "touch the sensor".to_string() } else { format!("open Unseal on your {}", agent.phone_kind().noun()) };
        Self { focus: false, ..Self::new("You\u{2019}re all set", format!("Next time Bitwarden is locked, choose \u{201c}Unlock with biometrics\u{201d} in the extension and {then}.")) }
    }
}

pub(super) fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
