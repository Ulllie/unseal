use std::time::Instant;

use tokio_util::sync::CancellationToken;
use unseal_crypto::Slot;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApproverKind {
    Phone,
    /// Biometrics of this computer: Touch ID.
    LocalBiometric,
}

impl ApproverKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ApproverKind::Phone => "phone",
            ApproverKind::LocalBiometric => "touch_id",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [ApproverKind::Phone, ApproverKind::LocalBiometric].into_iter().find(|k| k.as_str() == s)
    }
    pub fn slot_kind(self) -> &'static str {
        match self {
            ApproverKind::Phone => unseal_crypto::KIND_PHONE,
            ApproverKind::LocalBiometric => unseal_crypto::KIND_LOCAL_BIO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready,
    Unavailable(String),
    Unsupported(String),
    NotSetUp(String),
}

#[derive(Debug, Clone)]
pub struct UnlockRequest {
    pub rid: [u8; 16],
    pub user_id: String,
    /// Who asks: "Zen", "Google Chrome", ... or a description of the change (see `change_to`).
    pub browser: String,
    pub account: String,
    /// Set when the approval hands the key over to another way to unlock (its name).
    pub change_to: Option<String>,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultStatus {
    Ok,
    Expired,
    Unknown,
    DecryptFailed,
    Cancelled,
}

impl ResultStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ResultStatus::Ok => "ok",
            ResultStatus::Expired => "expired",
            ResultStatus::Unknown => "unknown",
            ResultStatus::DecryptFailed => "decrypt_failed",
            ResultStatus::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApproveError {
    #[error("denied")]
    Denied,
    #[error("expired")]
    Expired,
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

/// A successful approval: the remote secret plus a way to report the final outcome to the approver.
pub struct Approval {
    /// Phone: `share_p`; biometrics: `Z_bio` (32 bytes each).
    pub secret: Zeroizing<Vec<u8>>,
    pub report: Box<dyn FnOnce(ResultStatus) + Send>,
}

#[async_trait::async_trait]
pub trait Approver: Send + Sync {
    fn kind(&self) -> ApproverKind;
    /// Instant (< 20 ms), no network, no UI: used by `GetBiometricsStatus` (500 ms limit).
    fn availability(&self) -> Availability;
    /// Ask the user and obtain the approver's secret for `slot`. Must return by `req.expires_at`
    /// or when `cancel` fires.
    async fn approve(&self, req: &UnlockRequest, slot: &Slot, cancel: CancellationToken) -> Result<Approval, ApproveError>;
}
