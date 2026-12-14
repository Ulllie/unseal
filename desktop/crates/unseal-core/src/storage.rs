//! On-disk formats (all under the data dir, 0700):
//!   config.json            { desktop_id, name, hw_mode, created_at }  (public data)
//!   vault/<sha256(uid)>.blob   VaultBlob v2 (CBOR), 0600, atomic write
//! The `SecureKeyStore` (Keychain) holds d_static, m_se_handle, m_bio and `owner`: the chosen way to unlock
//! and the paired phone with its secrets. `owner` decides for whom keys are wrapped, so it is not a plain file.
use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unseal_crypto::VaultBlob;
use tokio::sync::watch;
use unseal_platform::{BiometricKey, BiometricState, HardwareKey, HardwareKeyMode, PlatformError, SecureKeyStore};
use zeroize::Zeroizing;

use crate::{hex, now_unix, unhex, ApproverKind};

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
    /// Only read once, from older versions: see `import_legacy_owner`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unlock_method: Option<String>,
}

/// The Touch ID key (`m_bio` in the key store).
#[derive(Serialize, Deserialize)]
struct BioRecord {
    handle: String,
    public: String,
    /// Fingerprints enrolled when the key was created; the key is dead once they change.
    enrolled_set: String,
}

/// `phone.json` of older versions, and the public part of `OwnerRecord::phone`.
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
struct PhoneRecord {
    #[serde(flatten)]
    public: PhoneFile,
    psk_lt: Zeroizing<String>,
    k_disc: Zeroizing<String>,
}

/// Who may open the saved keys (`owner` in the key store).
#[derive(Serialize, Deserialize, Clone, Default)]
struct OwnerRecord {
    /// `ApproverKind::as_str`
    method: Option<String>,
    phone: Option<PhoneRecord>,
}

#[derive(Clone)]
pub struct Identity {
    pub desktop_id: Vec<u8>,
    pub name: String,
    pub d_static_priv: Zeroizing<Vec<u8>>,
    pub d_static_pub: Vec<u8>,
}

/// What the phone says it is, inside the encrypted channel. Only for the texts: nothing is decided by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneKind {
    Iphone,
    Android,
    Other,
}

impl PhoneKind {
    /// `platform` of `hello`.
    pub fn from_platform(s: &str) -> Self {
        match s {
            "ios" => PhoneKind::Iphone,
            "android" => PhoneKind::Android,
            _ => PhoneKind::Other,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "ios",
            PhoneKind::Android => "android",
            PhoneKind::Other => "other",
        }
    }
    /// "your iPhone", "your Android phone"
    pub fn noun(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "iPhone",
            PhoneKind::Android => "Android phone",
            PhoneKind::Other => "phone",
        }
    }
    pub fn biometrics(self) -> &'static str {
        match self {
            PhoneKind::Iphone => "Face ID",
            PhoneKind::Android => "a fingerprint",
            PhoneKind::Other => "biometrics",
        }
    }
    /// "iPhone “Anna's iPhone”"; the name comes from the phone.
    pub fn label(self, name: &str) -> String {
        format!("{} \u{201c}{name}\u{201d}", self.noun())
    }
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

pub struct Storage {
    pub dir: PathBuf,
    pub keys: Arc<dyn SecureKeyStore>,
    pub hw: Arc<dyn HardwareKey>,
    pub bio: Option<Arc<dyn BiometricKey>>,
    /// Serializes read-modify-write of `owner`.
    owner_lock: Mutex<()>,
    owner_version: watch::Sender<u64>,
}

fn mode_str(m: HardwareKeyMode) -> &'static str {
    match m {
        HardwareKeyMode::SecureEnclave => "secure_enclave",
        HardwareKeyMode::KeychainFallback => "keychain_fallback",
    }
}

fn write_atomic(path: &std::path::Path, data: &[u8]) -> Result<(), StorageError> {
    // a name of its own, so two writers never share the file
    let mut id = [0u8; 8];
    getrandom::getrandom(&mut id).unwrap();
    let tmp = path.with_extension(format!("{}.tmp", hex(&id)));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let done = f.write_all(data).and_then(|_| f.sync_all()).and_then(|_| std::fs::rename(&tmp, path));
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
        std::fs::create_dir_all(dir.join("vault"))?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        let s = Self { dir, keys, hw, bio: None, owner_lock: Mutex::new(()), owner_version: watch::channel(0).0 };
        s.import_legacy_owner()?;
        s.discard_unused_secrets()?;
        Ok(s)
    }

    /// Before Unseal is set up nothing depends on its secrets, so any that exist are replaced: another
    /// program may have put them there in advance, to know them later.
    fn discard_unused_secrets(&self) -> Result<(), StorageError> {
        let owner = self.owner()?;
        let in_use = owner.method.is_some() || owner.phone.is_some() || std::fs::read_dir(self.dir.join("vault"))?.next().is_some();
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

    // ---- how the user wants to unlock ----

    /// `None`: nothing stored. A key store that cannot be read is an error, never "nothing chosen".
    fn owner(&self) -> Result<OwnerRecord, StorageError> {
        match self.keys.get("owner")? {
            Some(b) => serde_json::from_slice(&b).map_err(|e| StorageError::Other(format!("owner record: {e}"))),
            None => Ok(OwnerRecord::default()),
        }
    }

    fn update_owner(&self, change: impl FnOnce(&mut OwnerRecord) -> bool) -> Result<bool, StorageError> {
        let _g = self.owner_lock.lock().unwrap();
        let mut r = self.owner()?;
        if !change(&mut r) {
            return Ok(false);
        }
        self.keys.put("owner", &Zeroizing::new(serde_json::to_vec(&r).unwrap()))?;
        self.owner_version.send_modify(|v| *v += 1);
        Ok(true)
    }

    /// Fires whenever the chosen method or the paired phone changes.
    pub fn owner_changes(&self) -> watch::Receiver<u64> {
        self.owner_version.subscribe()
    }

    /// Versions before the `owner` record kept the choice in `config.json` and `phone.json`. Needs the old
    /// phone secrets in the key store, so editing the files alone is not enough.
    fn import_legacy_owner(&self) -> Result<(), StorageError> {
        if self.keys.get("owner")?.is_some() {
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
        self.update_owner(|r| {
            *r = OwnerRecord { method: Some(method.as_str().into()), phone };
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
        let r = self.owner().inspect_err(|e| tracing::warn!(error = %e, "cannot read the chosen method")).ok()?;
        match r.method.as_deref().and_then(ApproverKind::parse) {
            Some(ApproverKind::Phone) if r.phone.is_none() => None,
            m => m,
        }
    }

    /// Low level: `UnlockCoordinator::change_owner` is the way that asks the user.
    pub fn set_method(&self, m: Option<ApproverKind>) -> Result<(), StorageError> {
        self.update_owner(|r| {
            r.method = m.map(|m| m.as_str().into());
            true
        })
        .map(|_| ())
    }

    // ---- Touch ID key ----

    /// The stored record, unless the fingerprints are known to have changed since.
    fn bio_record(&self) -> Result<Option<BioRecord>, StorageError> {
        let Some(bio) = &self.bio else { return Ok(None) };
        let Some(raw) = self.keys.get("m_bio")? else { return Ok(None) };
        let r: BioRecord = serde_json::from_slice(&raw).map_err(|e| StorageError::Other(e.to_string()))?;
        Ok(bio.enrolled_set().is_none_or(|now| hex(&now) == r.enrolled_set).then_some(r))
    }

    /// Public half of the Touch ID key, if there is one that still works.
    pub fn bio_public(&self) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.bio_record()?.and_then(|r| unhex(&r.public)))
    }

    /// Handle of the key with this public half, if it still works.
    pub fn bio_handle(&self, public: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.bio_record()?.filter(|r| r.public == hex(public)).and_then(|r| unhex(&r.handle)))
    }

    /// Will the Touch ID key with this public half never work again, because the fingerprints have changed?
    /// `false` also when that cannot be told right now.
    pub fn bio_key_lost(&self, public: &[u8]) -> bool {
        let readable = self.bio.as_ref().is_some_and(|b| b.state() == BiometricState::Ready && b.enrolled_set().is_some());
        readable && matches!(self.bio_handle(public), Ok(None))
    }

    /// Public half of the Touch ID key; creates the key if there is none or the old one is dead.
    /// `None`: Touch ID cannot be used right now.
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

    /// Loads or creates desktop identity + D_static. Refuses to silently switch hardware mode.
    pub fn identity(&self, default_name: &str) -> Result<Identity, StorageError> {
        let cfg_path = self.dir.join("config.json");
        // only a missing file is created: after any other error the existing identity must survive
        let cfg: ConfigFile = match read_if_exists(&cfg_path)? {
            Some(b) => serde_json::from_slice(&b).map_err(|e| StorageError::Other(e.to_string()))?,
            None => {
                let mut id = [0u8; 16];
                getrandom::getrandom(&mut id).unwrap();
                let c = ConfigFile { desktop_id: hex(&id), name: default_name.into(), hw_mode: mode_str(self.hw.mode()).into(), created_at: now_unix(), unlock_method: None };
                write_atomic(&cfg_path, &serde_json::to_vec_pretty(&c).unwrap())?;
                c
            }
        };
        if cfg.hw_mode != mode_str(self.hw.mode()) {
            return Err(StorageError::Other(format!(
                "hardware key mode changed ({} -> {}); refusing to switch silently",
                cfg.hw_mode,
                mode_str(self.hw.mode())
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

    pub fn hw_mode(&self) -> HardwareKeyMode {
        self.hw.mode()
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

    pub fn load_pairing(&self) -> Result<Option<PhonePairing>, StorageError> {
        let Some(p) = self.owner()?.phone else { return Ok(None) };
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
        self.update_owner(|r| {
            *r = OwnerRecord { method: Some(ApproverKind::Phone.as_str().into()), phone: Some(phone) };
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
        let done = self.update_owner(|r| {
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
        Ok(true)
    }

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

    /// Turn unlocking off: forget the phone, the Touch ID key and all saved accounts. The identity of this Mac stays.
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
        for k in ["d_static", "owner", "m_se_handle", "m_bio"] {
            self.keys.delete(k)?;
        }
        self.owner_version.send_modify(|v| *v += 1);
        Ok(())
    }
}
