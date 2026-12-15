use std::sync::Mutex;

use security_framework::{
    os::macos::keychain::SecKeychain,
    passwords::{delete_generic_password, get_generic_password},
};
use unseal_platform::{PlatformError, SecureKeyStore};
use zeroize::Zeroizing;

const SERVICE: &str = "com.unseal.desktop";
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// File-based login keychain (generic passwords). ACL = creating app (no entitlements needed).
pub struct KeychainStore {
    service: &'static str,
    /// `put` removes the item for a moment, which nobody may take for "not there".
    lock: Mutex<()>,
}

impl Default for KeychainStore {
    fn default() -> Self {
        Self { service: SERVICE, lock: Mutex::new(()) }
    }
}

impl KeychainStore {
    fn remove(&self, name: &str) -> Result<(), PlatformError> {
        match delete_generic_password(self.service, name) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
            Err(e) => Err(PlatformError::Other(format!("keychain delete: {e}"))),
        }
    }
}

impl SecureKeyStore for KeychainStore {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
        let _g = self.lock.lock().unwrap();
        match get_generic_password(self.service, name) {
            Ok(v) => Ok(Some(Zeroizing::new(v))),
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(PlatformError::Other(format!("keychain get: {e}"))),
        }
    }
    /// Always a new item: changing an existing one would keep its access list, and with it the access of
    /// whoever created it. Adding fails if someone else is quicker, instead of writing into their item.
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError> {
        let _g = self.lock.lock().unwrap();
        let old = get_generic_password(self.service, name).ok().map(Zeroizing::new);
        self.remove(name)?;
        let add = |v: &[u8]| SecKeychain::default().and_then(|k| k.add_generic_password(self.service, name, v));
        add(value).map_err(|e| {
            if let Some(old) = &old {
                let _ = add(old);
            }
            PlatformError::Other(format!("keychain put: {e}"))
        })
    }
    fn delete(&self, name: &str) -> Result<(), PlatformError> {
        let _g = self.lock.lock().unwrap();
        self.remove(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An item another program has prepared, open to everyone, is replaced together with its access list.
    /// Uses items of its own in the login keychain and removes them.
    #[test]
    fn a_prepared_item_is_not_reused() {
        let s = KeychainStore { service: "com.unseal.desktop.test", lock: Mutex::new(()) };
        let security = |args: &[&str]| std::process::Command::new("/usr/bin/security").args(args).output().unwrap();
        let name = format!("prepared-{}", std::process::id());
        if !security(&["add-generic-password", "-A", "-s", s.service, "-a", &name, "-w", "theirs"]).status.success() {
            eprintln!("skipped: no usable login keychain");
            return;
        }
        let before = created(&s, &name);
        std::thread::sleep(std::time::Duration::from_millis(1100)); // the date has whole seconds
        s.put(&name, b"ours").unwrap();
        let after = created(&s, &name);
        let value = s.get(&name).unwrap().unwrap().to_vec();
        s.put(&name, b"ours 2").unwrap();
        let second = s.get(&name).unwrap().unwrap().to_vec();
        s.delete(&name).unwrap();
        assert_eq!((value.as_slice(), second.as_slice()), (b"ours".as_slice(), b"ours 2".as_slice()));
        assert_ne!(before, after, "a new item, not the prepared one");
        assert!(s.get(&name).unwrap().is_none());
    }

    /// Attributes only: does not read the secret, so macOS asks nothing.
    fn created(s: &KeychainStore, name: &str) -> String {
        let o = std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", s.service, "-a", name]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().find(|l| l.contains("\"cdat\"")).expect("creation date").to_string()
    }
}
