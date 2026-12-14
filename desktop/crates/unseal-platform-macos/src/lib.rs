//! macOS implementations: Secure Enclave via a CryptoKit shim, Keychain via Security.framework.
mod bio;
mod dnssd;
mod keychain;
mod notify;
mod peer;
mod se;

pub use bio::{MacOwner, TouchIdKey};
pub use dnssd::DnsSd;
pub use notify::OsaNotifier;
pub use peer::browser_behind;
pub use keychain::{FileStore, KeychainStore};
pub use se::{KeychainFallbackKey, SecureEnclaveKey};

use unseal_platform::HardwareKey;

/// Picks Secure Enclave if it works in this build, otherwise the explicit fallback.
/// Returns the key impl and a human-readable reason for the UI/log.
pub fn select_hardware_key(allow_fallback: bool) -> (Box<dyn HardwareKey>, String) {
    match SecureEnclaveKey::probe() {
        Ok(()) => (Box::new(SecureEnclaveKey), "Secure Enclave (CryptoKit)".into()),
        Err(e) if allow_fallback => {
            tracing::warn!(reason = %e, "Secure Enclave unavailable: using KEYCHAIN FALLBACK (weaker binding to this Mac)");
            (Box::new(KeychainFallbackKey), format!("Keychain fallback (Secure Enclave unavailable: {e})"))
        }
        Err(e) => panic!("Secure Enclave unavailable ({e}) and fallback not allowed"),
    }
}
