//! macOS: Secure Enclave and Touch ID via CryptoKit (`swift/UnsealSE`), Keychain, Bonjour, code signatures.
//! The public names are the same in every platform crate; the agent uses nothing else.
#![cfg(target_os = "macos")]
mod bio;
mod dnssd;
mod keychain;
pub mod login_item;
mod notify;
mod peer;
mod se;

use std::{path::Path, process::Command, sync::Arc};

use unseal_platform::{BiometricKey, HardwareKey, HardwareKeyMode, PlatformError, SecureKeyStore, SoftwareKey};

pub use bio::{OwnerDialog, TouchIdKey};
pub use dnssd::DnsSd;
pub use keychain::KeychainStore;
pub use notify::Notifications;
pub use peer::{browser_behind, Peer};
pub use se::SecureEnclaveKey;

extern "C" {
    fn unseal_reduce_motion() -> i32;
}

/// Where the secrets are, and what to call that place in About. The folder is for systems that need one.
pub fn key_store(_dir: &Path) -> Result<(Arc<dyn SecureKeyStore>, &'static str), PlatformError> {
    Ok((Arc::new(KeychainStore::default()), "macOS Keychain (file-based)"))
}

/// The key of this Mac and how it is bound. Without a working Secure Enclave only with `allow_fallback`.
/// `saved_mode`: what an existing installation uses, for systems that have a choice.
pub fn hardware_key(_saved_mode: Option<&str>, allow_fallback: bool) -> Result<(Arc<dyn HardwareKey>, String), PlatformError> {
    match SecureEnclaveKey::probe() {
        Ok(()) => Ok((Arc::new(SecureEnclaveKey), "Secure Enclave (CryptoKit)".into())),
        Err(e) if allow_fallback => {
            tracing::warn!(reason = %e, "Secure Enclave unavailable: using KEYCHAIN FALLBACK (weaker binding to this Mac)");
            Ok((Arc::new(SoftwareKey(HardwareKeyMode::KeychainFallback)), format!("Keychain fallback (Secure Enclave unavailable: {e})")))
        }
        Err(e) => Err(e),
    }
}

/// `None` on a system where Unseal cannot unlock with the computer's own biometrics yet.
pub fn biometrics() -> Option<Arc<dyn BiometricKey>> {
    Some(Arc::new(TouchIdKey))
}

pub fn computer_name() -> Option<String> {
    let out = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// No memory of this process in crash reports.
pub fn protect_process() {
    // SAFETY: plain call with a valid struct.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &libc::rlimit { rlim_cur: 0, rlim_max: 0 }) };
}

pub fn reduce_motion() -> bool {
    // SAFETY: no arguments, no state.
    unsafe { unseal_reduce_motion() == 1 }
}

/// Unseal cannot start. Whoever started it sees stderr.
pub fn show_error(text: &str) {
    eprintln!("unseal-agent: {text}");
}
