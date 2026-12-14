//! `vault/<sha256(account id)>.blob`: the encrypted key of every connected account.
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use unseal_crypto::VaultBlob;

use super::{read_if_exists, write_atomic, Storage, StorageError};
use crate::hex;

impl Storage {
    fn blob_path(&self, user_id: &str) -> PathBuf {
        self.dir.join("vault").join(format!("{}.blob", hex(&Sha256::digest(user_id.as_bytes()))))
    }

    pub fn vault_load(&self, user_id: &str) -> Result<Option<VaultBlob>, StorageError> {
        let Some(b) = read_if_exists(&self.blob_path(user_id))? else { return Ok(None) };
        let blob = VaultBlob::from_bytes(&b).map_err(|e| StorageError::Other(e.to_string()))?;
        if blob.header.bw_user_id != user_id {
            return Err(StorageError::Other("the saved key belongs to another account".into()));
        }
        Ok(Some(blob))
    }

    pub fn vault_save(&self, blob: &VaultBlob) -> Result<(), StorageError> {
        write_atomic(&self.blob_path(&blob.header.bw_user_id), &blob.to_bytes())
    }

    pub fn vault_remove(&self, user_id: &str) -> Result<(), StorageError> {
        match std::fs::remove_file(self.blob_path(user_id)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Ids of all enrolled accounts.
    pub fn vault_list(&self) -> Vec<String> {
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(self.dir.join("vault")) {
            for e in rd.flatten() {
                if let Ok(b) = std::fs::read(e.path()) {
                    if let Ok(blob) = VaultBlob::from_bytes(&b) {
                        out.push(blob.header.bw_user_id);
                    }
                }
            }
        }
        out
    }

    /// Files without other slots are removed.
    pub(super) fn vault_remove_phone_slots(&self) -> Result<(), StorageError> {
        for e in std::fs::read_dir(self.dir.join("vault"))?.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("blob") {
                continue;
            }
            if let Ok(mut blob) = VaultBlob::from_bytes(&std::fs::read(&path)?) {
                blob.remove_kind(unseal_crypto::KIND_PHONE);
                if blob.slots.is_empty() {
                    std::fs::remove_file(&path)?;
                } else {
                    write_atomic(&path, &blob.to_bytes())?;
                }
            }
        }
        Ok(())
    }
}
