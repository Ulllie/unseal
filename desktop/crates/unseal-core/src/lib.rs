//! Core logic, no OS dependencies (everything platform-specific comes in through `unseal-platform` traits).
pub mod approver;
pub mod biometric;
pub mod coordinator;
pub mod storage;

pub use approver::{Approval, ApproveError, Approver, ApproverKind, Availability, ResultStatus, UnlockRequest};
pub use biometric::BiometricApprover;
pub use coordinator::{short_account, Enrollment, NewOwner, PendingOffer, StatusKind, UnlockCoordinator, UnlockEvent};
pub use storage::{Identity, PhonePairing, Storage};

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
