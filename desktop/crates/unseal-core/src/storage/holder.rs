//! Who holds the saved keys: the chosen way to unlock and the paired phone, in one record of the key store.
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::{read_if_exists, write_atomic, ConfigFile, Storage, StorageError};
use crate::{hex, unhex, ApproverKind, PhoneKind};

/// Name of `HolderRecord` in the key store.
pub(super) const KEY: &str = "owner";

/// `phone.json` of older versions, and the public part of `HolderRecord::phone`.
#[derive(Serialize, Deserialize, Clone)]
struct PhoneFile {
    phone_id: String,
    name: String,
    p_static_pub: String,
    p_unlock_pub: String,
    paired_at: u64,
    /// `PhoneKind::as_str`. Missing in records made before there was an app for Android.
    #[serde(default = "iphone")]
    platform: String,
}

fn iphone() -> String {
    PhoneKind::Iphone.as_str().into()
}

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct PhoneRecord {
    #[serde(flatten)]
    public: PhoneFile,
    psk_lt: Zeroizing<String>,
    k_disc: Zeroizing<String>,
}

/// Who may open the saved keys. In the key store it is called `owner`: that name must stay.
#[derive(Serialize, Deserialize, Clone, Default)]
pub(super) struct HolderRecord {
    /// `ApproverKind::as_str`
    pub(super) method: Option<String>,
    pub(super) phone: Option<PhoneRecord>,
}

#[derive(Clone)]
pub struct PhonePairing {
    pub phone_id: Vec<u8>,
    pub name: String,
    pub kind: PhoneKind,
    pub p_static_pub: Vec<u8>,
    pub p_unlock_pub: Vec<u8>,
    pub psk_lt: Zeroizing<Vec<u8>>,
    pub k_disc: Zeroizing<Vec<u8>>,
    pub paired_at: u64,
}

impl PhonePairing {
    pub fn label(&self) -> String {
        self.kind.label(&self.name)
    }
}

impl Storage {
    /// `None`: nothing stored. A key store that cannot be read is an error, never "nothing chosen".
    pub(super) fn holder(&self) -> Result<HolderRecord, StorageError> {
        match self.keys.get(KEY)? {
            Some(b) => serde_json::from_slice(&b).map_err(|e| StorageError::Other(format!("owner record: {e}"))),
            None => Ok(HolderRecord::default()),
        }
    }

    fn update_holder(&self, change: impl FnOnce(&mut HolderRecord) -> bool) -> Result<bool, StorageError> {
        let _g = self.holder_lock.lock().unwrap();
        let mut r = self.holder()?;
        if !change(&mut r) {
            return Ok(false);
        }
        self.keys.put(KEY, &Zeroizing::new(serde_json::to_vec(&r).unwrap()))?;
        self.holder_version.send_modify(|v| *v += 1);
        Ok(true)
    }

    /// Fires whenever the chosen method or the paired phone changes.
    pub fn holder_changes(&self) -> watch::Receiver<u64> {
        self.holder_version.subscribe()
    }

    /// Versions before this record kept the choice in `config.json` and `phone.json`. Needs the old
    /// phone secrets in the key store, so editing the files alone is not enough.
    pub(super) fn import_legacy(&self) -> Result<(), StorageError> {
        if self.keys.get(KEY)?.is_some() {
            return Ok(());
        }
        let (cfg_path, phone_path) = (self.dir.join("config.json"), self.dir.join("phone.json"));
        let mut cfg: Option<ConfigFile> = match read_if_exists(&cfg_path)? {
            Some(b) => Some(serde_json::from_slice(&b).map_err(|e| StorageError::Other(e.to_string()))?),
            None => None,
        };
        let phone = match (read_if_exists(&phone_path)?, self.keys.get("psk_lt")?, self.keys.get("k_disc")?) {
            (Some(b), Some(p), Some(k)) => {
                let public: PhoneFile = serde_json::from_slice(&b).map_err(|e| StorageError::Other(e.to_string()))?;
                Some(PhoneRecord { public, psk_lt: Zeroizing::new(hex(&p)), k_disc: Zeroizing::new(hex(&k)) })
            }
            _ => None,
        };
        let touch = cfg.as_mut().and_then(|c| c.unlock_method.take()).as_deref() == Some(ApproverKind::LocalBiometric.as_str());
        let touch = touch && self.keys.get("m_bio")?.is_some();
        if !touch && phone.is_none() {
            return Ok(());
        }
        let method = if touch { ApproverKind::LocalBiometric } else { ApproverKind::Phone };
        self.update_holder(|r| {
            *r = HolderRecord { method: Some(method.as_str().into()), phone };
            true
        })?;
        self.keys.delete("psk_lt")?;
        self.keys.delete("k_disc")?;
        let _ = std::fs::remove_file(&phone_path);
        match cfg {
            Some(c) => write_atomic(&cfg_path, &serde_json::to_vec_pretty(&c).unwrap()),
            None => Ok(()),
        }
    }

    /// The chosen method, or `None` if nothing usable has been set up yet.
    pub fn method(&self) -> Option<ApproverKind> {
        let r = self.holder().inspect_err(|e| tracing::warn!(error = %e, "cannot read the chosen method")).ok()?;
        match r.method.as_deref().and_then(ApproverKind::parse) {
            Some(ApproverKind::Phone) if r.phone.is_none() => None,
            m => m,
        }
    }

    /// Low level: `UnlockCoordinator::change_holder` is the way that asks the user.
    pub fn set_method(&self, m: Option<ApproverKind>) -> Result<(), StorageError> {
        self.update_holder(|r| {
            r.method = m.map(|m| m.as_str().into());
            true
        })
        .map(|_| ())
    }

    pub fn load_pairing(&self) -> Result<Option<PhonePairing>, StorageError> {
        let Some(p) = self.holder()?.phone else { return Ok(None) };
        let bad = || StorageError::Other("bad phone record".into());
        let f = p.public;
        Ok(Some(PhonePairing {
            phone_id: unhex(&f.phone_id).ok_or_else(bad)?,
            name: f.name,
            kind: PhoneKind::from_platform(&f.platform),
            p_static_pub: unhex(&f.p_static_pub).ok_or_else(bad)?,
            p_unlock_pub: unhex(&f.p_unlock_pub).ok_or_else(bad)?,
            psk_lt: Zeroizing::new(unhex(&p.psk_lt).ok_or_else(bad)?),
            k_disc: Zeroizing::new(unhex(&p.k_disc).ok_or_else(bad)?),
            paired_at: f.paired_at,
        }))
    }

    /// Is `p` still the paired phone? Every pairing has its own random `psk_lt`.
    pub fn is_paired(&self, p: &PhonePairing) -> bool {
        self.load_pairing().ok().flatten().is_some_and(|now| now.psk_lt == p.psk_lt)
    }

    /// Replaces the phone and chooses it as the way to unlock. Low level, like `set_method`.
    pub fn save_pairing(&self, p: &PhonePairing) -> Result<(), StorageError> {
        let public = PhoneFile { phone_id: hex(&p.phone_id), name: p.name.clone(), p_static_pub: hex(&p.p_static_pub), p_unlock_pub: hex(&p.p_unlock_pub), paired_at: p.paired_at, platform: p.kind.as_str().into() };
        let phone = PhoneRecord { public, psk_lt: Zeroizing::new(hex(&p.psk_lt)), k_disc: Zeroizing::new(hex(&p.k_disc)) };
        self.update_holder(|r| {
            *r = HolderRecord { method: Some(ApproverKind::Phone.as_str().into()), phone: Some(phone) };
            true
        })
        .map(|_| ())
    }

    /// Unpair: forget the phone and delete every phone slot (files without slots are removed).
    pub fn clear_pairing(&self) -> Result<(), StorageError> {
        self.forget_phone(None).map(|_| ())
    }

    /// Unpair `p`, unless another phone has been paired since. `false`: nothing was done.
    pub fn clear_pairing_of(&self, p: &PhonePairing) -> Result<bool, StorageError> {
        self.forget_phone(Some(p))
    }

    fn forget_phone(&self, only: Option<&PhonePairing>) -> Result<bool, StorageError> {
        let only = only.map(|p| Zeroizing::new(hex(&p.psk_lt)));
        let done = self.update_holder(|r| {
            if only.is_some_and(|psk| r.phone.as_ref().is_none_or(|p| p.psk_lt != psk)) {
                return false;
            }
            r.phone = None;
            if r.method.as_deref() == Some(ApproverKind::Phone.as_str()) {
                r.method = None;
            }
            true
        })?;
        if !done {
            return Ok(false);
        }
        self.vault_remove_phone_slots()?;
        Ok(true)
    }
}
