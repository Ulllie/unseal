//! On-disk formats (all under the data dir, 0700):
//!   config.json            { desktop_id, name, hw_mode, created_at }  (public data)
//!   vault/<sha256(uid)>.blob   VaultBlob v2 (CBOR), 0600, atomic write
//! The `SecureKeyStore` (Keychain on a Mac) holds d_static, m_se_handle, m_bio and `owner`: the chosen way to unlock
//! and the paired phone with its secrets. `owner` decides for whom keys are wrapped, so it is not a plain file.
//!
//! These names are on the computers of users: changing one loses their data.
//! Here: opening, the identity of this computer and its keys. `holder`, `biometric_key` and `vault` have the rest.
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use unseal_platform::{files, BiometricKey, HardwareKey, PlatformError, SecureKeyStore};
use zeroize::Zeroizing;

use crate::{hex, now_unix, unhex};

mod holder;
mod biometric_key;
mod vault;

pub use holder::PhonePairing;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("io: {0}")]
    Io(String),
    #[error("platform: {0}")]
    Platform(#[from] PlatformError),
    #[error("{0}")]
    Other(String),
}
impl From<std::io::Error> for StorageError {
    fn from(e: std::io::Error) -> Self {
        StorageError::Io(e.to_string())
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct ConfigFile {
    desktop_id: String,
    name: String,
    hw_mode: String,
    created_at: u64,
    /// Only read once, from older versions: see `import_legacy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unlock_method: Option<String>,
}

#[derive(Clone)]
pub struct Identity {
    pub desktop_id: Vec<u8>,
    pub name: String,
    pub d_static_priv: Zeroizing<Vec<u8>>,
    pub d_static_pub: Vec<u8>,
}

pub struct Storage {
    pub dir: PathBuf,
    pub keys: Arc<dyn SecureKeyStore>,
    pub hw: Arc<dyn HardwareKey>,
    pub bio: Option<Arc<dyn BiometricKey>>,
    /// Serializes read-modify-write of `HolderRecord`.
    holder_lock: Mutex<()>,
    holder_version: watch::Sender<u64>,
}

/// `hw_mode` of an installation that exists already: what its keys are bound to.
pub fn saved_hw_mode(dir: &std::path::Path) -> Option<String> {
    let cfg: ConfigFile = serde_json::from_slice(&read_if_exists(&dir.join("config.json")).ok()??).ok()?;
    Some(cfg.hw_mode)
}

fn write_atomic(path: &std::path::Path, data: &[u8]) -> Result<(), StorageError> {
    // a name of its own, so two writers never share the file
    let mut id = [0u8; 8];
    getrandom::getrandom(&mut id).unwrap();
    let tmp = path.with_extension(format!("{}.tmp", hex(&id)));
    let mut f = files::create_private(&tmp)?;
    let written = f.write_all(data).and_then(|_| f.sync_all());
    drop(f); // Windows does not rename an open file
    let done = written.and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(done?)
}

fn read_if_exists(path: &std::path::Path) -> Result<Option<Vec<u8>>, StorageError> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl Storage {
    pub fn open(dir: PathBuf, keys: Arc<dyn SecureKeyStore>, hw: Arc<dyn HardwareKey>) -> Result<Self, StorageError> {
        files::private_dir(&dir)?;
        std::fs::create_dir_all(dir.join("vault"))?;
        let s = Self { dir, keys, hw, bio: None, holder_lock: Mutex::new(()), holder_version: watch::channel(0).0 };
        s.import_legacy()?;
        s.discard_unused_secrets()?;
        Ok(s)
    }

    /// Before Unseal is set up nothing depends on its secrets, so any that exist are replaced: another
    /// program may have put them there in advance, to know them later.
    fn discard_unused_secrets(&self) -> Result<(), StorageError> {
        let holder = self.holder()?;
        let in_use = holder.method.is_some() || holder.phone.is_some() || std::fs::read_dir(self.dir.join("vault"))?.next().is_some();
        if !in_use {
            for k in ["d_static", "m_se_handle", "m_bio"] {
                self.keys.delete(k)?;
            }
        }
        Ok(())
    }

    pub fn with_biometrics(mut self, bio: Arc<dyn BiometricKey>) -> Self {
        self.bio = Some(bio);
        self
    }

    /// Loads or creates desktop identity + D_static. Refuses to silently switch hardware mode.
    pub fn identity(&self, default_name: &str) -> Result<Identity, StorageError> {
        let cfg_path = self.dir.join("config.json");
        // only a missing file is created: after any other error the existing identity must survive
        let cfg: ConfigFile = match read_if_exists(&cfg_path)? {
            Some(b) => serde_json::from_slice(&b).map_err(|e| StorageError::Other(e.to_string()))?,
            None => {
                let mut id = [0u8; 16];
                getrandom::getrandom(&mut id).unwrap();
                let c = ConfigFile { desktop_id: hex(&id), name: default_name.into(), hw_mode: self.hw.mode().as_str().into(), created_at: now_unix(), unlock_method: None };
                write_atomic(&cfg_path, &serde_json::to_vec_pretty(&c).unwrap())?;
                c
            }
        };
        if cfg.hw_mode != self.hw.mode().as_str() {
            return Err(StorageError::Other(format!(
                "hardware key mode changed ({} -> {}); refusing to switch silently",
                cfg.hw_mode,
                self.hw.mode().as_str()
            )));
        }
        let kp_priv = match self.keys.get("d_static")? {
            Some(k) => k,
            None => {
                let kp = unseal_proto::generate_static_keypair();
                self.keys.put("d_static", &kp.private_key)?;
                Zeroizing::new(kp.private_key)
            }
        };
        let d_static_pub = unseal_proto::public_from_private(kp_priv.to_vec()).map_err(|e| StorageError::Other(e.to_string()))?;
        Ok(Identity { desktop_id: unhex(&cfg.desktop_id).ok_or_else(|| StorageError::Other("bad desktop_id".into()))?, name: cfg.name, d_static_priv: kp_priv, d_static_pub })
    }

    /// `M_se`: (handle, public). Created on first use; the handle is kept in the key store.
    pub fn m_se(&self) -> Result<(Zeroizing<Vec<u8>>, Vec<u8>), StorageError> {
        let handle = match self.keys.get("m_se_handle")? {
            Some(h) => h,
            None => {
                let (h, _pub) = self.hw.create()?;
                self.keys.put("m_se_handle", &h)?;
                Zeroizing::new(h)
            }
        };
        let p = self.hw.public(&handle)?;
        Ok((handle, p))
    }

    /// Turn unlocking off: forget the phone, the biometric key and all saved accounts. The identity of this computer stays.
    pub fn turn_off(&self) -> Result<(), StorageError> {
        self.clear_pairing()?;
        for id in self.vault_list() {
            self.vault_remove(&id)?;
        }
        self.set_method(None)?;
        self.keys.delete("m_bio")?;
        Ok(())
    }

    /// Forget everything (explicit user action).
    pub fn forget_all(&self) -> Result<(), StorageError> {
        let _ = std::fs::remove_dir_all(self.dir.join("vault"));
        let _ = std::fs::create_dir_all(self.dir.join("vault"));
        let _ = std::fs::remove_file(self.dir.join("config.json"));
        for k in ["d_static", holder::KEY, "m_se_handle", "m_bio"] {
            self.keys.delete(k)?;
        }
        self.holder_version.send_modify(|v| *v += 1);
        Ok(())
    }
}
