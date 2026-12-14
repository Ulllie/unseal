//! Phone side of the desktop: pairing (QR + SAS) and unlock sessions.
mod net;
mod pairing;
mod service;

pub use pairing::{PairingControl, PairingEvent, PairingGate, PairingSession};
pub use service::{PhoneApprover, PhoneService};
