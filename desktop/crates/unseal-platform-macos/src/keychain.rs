use std::{os::unix::fs::PermissionsExt, path::PathBuf};

use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};
use unseal_platform::{PlatformError, SecureKeyStore};
use zeroize::Zeroizing;

const SERVICE: &str = "com.unseal.desktop";
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// File-based login keychain (generic passwords). ACL = creating app (no entitlements needed).
pub struct KeychainStore;

impl SecureKeyStore for KeychainStore {
    fn describe(&self) -> &'static str {
        "macOS Keychain (file-based)"
    }
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
        match get_generic_password(SERVICE, name) {
            Ok(v) => Ok(Some(Zeroizing::new(v))),
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(PlatformError::Other(format!("keychain get: {e}"))),
        }
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError> {
        set_generic_password(SERVICE, name, value).map_err(|e| PlatformError::Other(format!("keychain put: {e}")))
    }
    fn delete(&self, name: &str) -> Result<(), PlatformError> {
        match delete_generic_password(SERVICE, name) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
            Err(e) => Err(PlatformError::Other(format!("keychain delete: {e}"))),
        }
    }
}

/// DEV/TEST ONLY: 0600 files in a directory. Never selected silently (explicit flag / env), shown in About.
pub struct FileStore {
    pub dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(Self { dir })
    }
    fn path(&self, name: &str) -> PathBuf {
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        self.dir.join(safe)
    }
}

impl SecureKeyStore for FileStore {
    fn describe(&self) -> &'static str {
        "INSECURE dev file store"
    }
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
        match std::fs::read(self.path(name)) {
            Ok(v) => Ok(Some(Zeroizing::new(v))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(PlatformError::Other(e.to_string())),
        }
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError> {
        let p = self.path(name);
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, value).map_err(|e| PlatformError::Other(e.to_string()))?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| PlatformError::Other(e.to_string()))?;
        std::fs::rename(&tmp, &p).map_err(|e| PlatformError::Other(e.to_string()))
    }
    fn delete(&self, name: &str) -> Result<(), PlatformError> {
        match std::fs::remove_file(self.path(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(PlatformError::Other(e.to_string())),
        }
    }
}
