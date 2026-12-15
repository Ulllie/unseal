//! `Approver` for the biometrics of this computer (Touch ID): the system prompt, then ECDH with the key it releases.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use tokio_util::sync::CancellationToken;
use unseal_crypto::{Recipient, Slot};
use unseal_platform::{words::BIOMETRICS, BiometricKey, BiometricState};
use zeroize::Zeroizing;

use crate::{Approval, ApproveError, Approver, ApproverKind, Availability, Storage, UnlockRequest};

static NEXT_PROMPT: AtomicU64 = AtomicU64::new(1);

pub struct BiometricApprover {
    storage: Arc<Storage>,
    key: Arc<dyn BiometricKey>,
}

impl BiometricApprover {
    /// `None` when `storage` was opened without a biometric key.
    pub fn new(storage: Arc<Storage>) -> Option<Self> {
        let key = storage.bio.clone()?;
        Some(Self { storage, key })
    }
}

/// Takes the prompt off the screen however `approve` ends, including when its task is aborted.
struct Prompt(Arc<dyn BiometricKey>, u64);
impl Drop for Prompt {
    fn drop(&mut self) {
        self.0.cancel(self.1);
    }
}

#[async_trait::async_trait]
impl Approver for BiometricApprover {
    fn kind(&self) -> ApproverKind {
        ApproverKind::LocalBiometric
    }

    fn availability(&self) -> Availability {
        let chosen = self.storage.method() == Some(ApproverKind::LocalBiometric);
        let current = match self.storage.bio_public() {
            Ok(p) => p.is_some(),
            Err(e) => return Availability::Unavailable(e.to_string()),
        };
        if !chosen && !current {
            return Availability::NotSetUp(format!("{BIOMETRICS} is not used"));
        }
        match self.key.state() {
            BiometricState::Ready => Availability::Ready,
            BiometricState::NoSensor => Availability::Unavailable(format!("no {BIOMETRICS} sensor connected")),
            BiometricState::NotEnrolled => Availability::Unavailable("no fingerprints enrolled".into()),
            BiometricState::Unavailable => Availability::Unavailable(format!("{BIOMETRICS} is unavailable right now")),
        }
    }

    async fn approve(&self, req: &UnlockRequest, slot: &Slot, cancel: CancellationToken) -> Result<Approval, ApproveError> {
        let Recipient::LocalBio { m_bio_pub } = &slot.recipient else { return Err(ApproveError::Other("not a biometric slot".into())) };
        let handle = self.storage.bio_handle(m_bio_pub).map_err(|e| ApproveError::Other(e.to_string()))?;
        let handle = handle.ok_or_else(|| ApproveError::Other("the fingerprints have changed".into()))?;
        let prompt = Prompt(self.key.clone(), NEXT_PROMPT.fetch_add(1, Ordering::Relaxed));
        let (key, id, e_pub) = (self.key.clone(), prompt.1, slot.e_pub.clone());
        // macOS shows it as "Unseal is trying to <reason>"
        let reason = match &req.change_to {
            Some(to) => format!("let {to} unlock Bitwarden ({}) instead of {BIOMETRICS}", req.account),
            None => format!("unlock Bitwarden ({}) in {}", req.account, req.browser),
        };
        let work = tokio::task::spawn_blocking(move || key.ecdh(&handle, &e_pub, &reason, id));
        let z = tokio::select! {
            r = work => r.map_err(|e| ApproveError::Other(e.to_string()))?.map_err(|e| {
                tracing::info!(reason = %e, "biometrics not confirmed");
                ApproveError::Denied
            })?,
            _ = cancel.cancelled() => return Err(ApproveError::Cancelled),
            _ = tokio::time::sleep_until(req.expires_at.into()) => return Err(ApproveError::Expired),
        };
        Ok(Approval { secret: Zeroizing::new(z.to_vec()), report: Box::new(|_| {}) })
    }
}
