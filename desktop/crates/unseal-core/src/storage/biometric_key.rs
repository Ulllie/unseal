//! The biometric key of this computer (Touch ID), and whether it still works.
use serde::{Deserialize, Serialize};
use unseal_platform::BiometricState;

use super::{Storage, StorageError};
use crate::{hex, unhex};

/// The biometric key (`m_bio` in the key store).
#[derive(Serialize, Deserialize)]
struct BioRecord {
    handle: String,
    public: String,
    /// Fingerprints enrolled when the key was created; the key is dead once they change.
    enrolled_set: String,
}

impl Storage {
    /// The stored record, unless the fingerprints are known to have changed since.
    fn bio_record(&self) -> Result<Option<BioRecord>, StorageError> {
        let Some(bio) = &self.bio else { return Ok(None) };
        let Some(raw) = self.keys.get("m_bio")? else { return Ok(None) };
        let r: BioRecord = serde_json::from_slice(&raw).map_err(|e| StorageError::Other(e.to_string()))?;
        Ok(bio.enrolled_set().is_none_or(|now| hex(&now) == r.enrolled_set).then_some(r))
    }

    /// Public half of the biometric key, if there is one that still works.
    pub fn bio_public(&self) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.bio_record()?.and_then(|r| unhex(&r.public)))
    }

    /// Handle of the key with this public half, if it still works.
    pub fn bio_handle(&self, public: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.bio_record()?.filter(|r| r.public == hex(public)).and_then(|r| unhex(&r.handle)))
    }

    /// Will the biometric key with this public half never work again, because the fingerprints have changed?
    /// `false` also when that cannot be told right now.
    pub fn bio_key_lost(&self, public: &[u8]) -> bool {
        let readable = self.bio.as_ref().is_some_and(|b| b.state() == BiometricState::Ready && b.enrolled_set().is_some());
        readable && matches!(self.bio_handle(public), Ok(None))
    }

    /// Public half of the biometric key; creates the key if there is none or the old one is dead.
    /// `None`: biometrics cannot be used right now.
    pub fn bio_ensure(&self) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(bio) = &self.bio else { return Ok(None) };
        if bio.state() != BiometricState::Ready {
            return Ok(None);
        }
        if let Some(p) = self.bio_public()? {
            return Ok(Some(p));
        }
        let Some(set) = bio.enrolled_set() else { return Ok(None) };
        let (handle, public) = bio.create()?;
        let r = BioRecord { handle: hex(&handle), public: hex(&public), enrolled_set: hex(&set) };
        self.keys.put("m_bio", &serde_json::to_vec(&r).unwrap())?;
        Ok(Some(public))
    }
}
