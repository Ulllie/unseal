//! Core logic, no OS dependencies (everything platform-specific comes in through `unseal-platform` traits).
//!
//! The tests are in `unseal-phone/tests`: they run this logic with a simulated phone on the other end.
pub mod approver;
pub mod biometric;
pub mod coordinator;
mod phone_kind;
pub mod storage;

pub use approver::{Approval, ApproveError, Approver, ApproverKind, Availability, ResultStatus, UnlockRequest};
pub use biometric::BiometricApprover;
pub use coordinator::{short_account, Enrollment, NewHolder, PendingOffer, OfferReason, StatusKind, UnlockCoordinator, UnlockEvent};
pub use phone_kind::PhoneKind;
pub use storage::{saved_hw_mode, Identity, PhonePairing, Storage};

/// Text from outside (phone name, browser name) as it may appear in a security question: one short line
/// without invisible characters or the quotes Unseal puts around names. `None`: nothing is left.
pub fn clean_text(raw: &str, max: usize) -> Option<String> {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{201c}' | '\u{201d}');
    let s: String = raw.chars().filter(|c| !hidden(*c)).take(max).collect();
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
}
pub fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
