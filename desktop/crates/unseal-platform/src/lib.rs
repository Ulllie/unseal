//! What Unseal needs from an operating system. One crate per system implements it (`unseal-platform-macos`,
//! `unseal-platform-windows`), all with the same names, so the agent picks one in a single line.
use zeroize::Zeroizing;

pub mod files;
mod software;
pub mod words;

pub use files::FileStore;
pub use software::SoftwareKey;

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("not available: {0}")]
    Unavailable(String),
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Other(String),
}

/// How the computer's share of the key is bound to this computer. Visible in UI and logs, never silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareKeyMode {
    /// P-256 key inside the Secure Enclave; non-extractable.
    SecureEnclave,
    /// DEV / FALLBACK: P-256 scalar in the file-based Keychain. Weaker binding.
    KeychainFallback,
    /// P-256 key inside the TPM of a PC; non-extractable.
    Tpm,
    /// P-256 scalar encrypted by Windows for this user: for a PC without a usable TPM. Weaker binding.
    DpapiFallback,
}

impl HardwareKeyMode {
    /// In `config.json` of users: never rename.
    pub fn as_str(self) -> &'static str {
        match self {
            HardwareKeyMode::SecureEnclave => "secure_enclave",
            HardwareKeyMode::KeychainFallback => "keychain_fallback",
            HardwareKeyMode::Tpm => "tpm",
            HardwareKeyMode::DpapiFallback => "dpapi_fallback",
        }
    }
}

/// A P-256 ECDH key the private part of which never leaves the platform (or, in fallback mode, the key store).
/// Public key: SEC1 uncompressed, 65 bytes. ECDH result: raw X coordinate, 32 bytes.
pub trait HardwareKey: Send + Sync {
    fn mode(&self) -> HardwareKeyMode;
    /// Create a key; returns an opaque handle (blob) to persist plus its public key.
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError>;
    fn public(&self, handle: &[u8]) -> Result<Vec<u8>, PlatformError>;
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8]) -> Result<Zeroizing<[u8; 32]>, PlatformError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BiometricState {
    Ready,
    /// No sensor, or the keyboard with the sensor is not connected.
    NoSensor,
    /// There is a sensor but no fingerprint has been added in the system settings.
    NotEnrolled,
    /// Temporarily unavailable (lid closed, too many failed attempts, ...).
    Unavailable,
}

/// A P-256 key the hardware uses only after a successful biometric check, and never again once the set
/// of enrolled fingerprints changes.
pub trait BiometricKey: Send + Sync {
    /// Fast, no UI.
    fn state(&self) -> BiometricState;
    /// Opaque digest of the enrolled fingerprints; `None` when it cannot be read right now.
    fn enrolled_set(&self) -> Option<Vec<u8>>;
    /// Create a key (no UI); returns an opaque handle and the public key.
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError>;
    /// Shows the system prompt and blocks until it is answered or `cancel(prompt)` is called.
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError>;
    /// Dismiss the prompt with this id. Also valid before the prompt is on screen.
    fn cancel(&self, prompt: u64);
}

/// Asks the owner of this computer to prove it, see `words::OWNER_PROOF`.
pub trait OwnerCheck: Send + Sync {
    /// Shows the system dialog ("Unseal is trying to <reason>") and blocks until it is answered.
    fn confirm(&self, reason: &str) -> Result<(), PlatformError>;
}

/// Small named secrets (static keys, PSKs, key blobs).
pub trait SecureKeyStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError>;
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError>;
    fn delete(&self, name: &str) -> Result<(), PlatformError>;
}

/// Local notifications ("open Unseal on your phone").
pub trait Notifier: Send + Sync {
    fn notify(&self, title: &str, body: &str);
}

/// mDNS / DNS-SD advertisement. Only alive while a request or pairing is pending.
pub trait Discovery: Send + Sync {
    /// Registers `_unseal._tcp` with instance name and TXT pairs; dropping the handle unregisters.
    fn advertise(&self, instance: &str, port: u16, txt: &[(&str, &str)]) -> Result<Box<dyn Send>, PlatformError>;
}
