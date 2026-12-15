use std::ffi::{c_char, CString};

use unseal_platform::{BiometricKey, BiometricState, OwnerCheck, PlatformError};
use zeroize::Zeroizing;

extern "C" {
    fn unseal_bio_state() -> i32;
    fn unseal_bio_enrolled_set(out: *mut u8, capacity: usize) -> usize;
    fn unseal_bio_create(out_pub: *mut u8, out_rep: *mut u8, rep_len: *mut usize) -> i32;
    fn unseal_bio_ecdh(rep: *const u8, rep_len: usize, peer_pub: *const u8, reason: *const c_char, prompt: u64, out_x: *mut u8) -> i32;
    fn unseal_bio_cancel(prompt: u64);
    fn unseal_owner_confirm(reason: *const c_char) -> i32;
}

/// Secure Enclave key released by Touch ID (`swift/UnsealSE/bio.swift`).
pub struct TouchIdKey;

impl BiometricKey for TouchIdKey {
    fn state(&self) -> BiometricState {
        match unsafe { unseal_bio_state() } {
            0 => BiometricState::Ready,
            1 => BiometricState::NoSensor,
            2 => BiometricState::NotEnrolled,
            _ => BiometricState::Unavailable,
        }
    }
    fn enrolled_set(&self) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; 256];
        let n = unsafe { unseal_bio_enrolled_set(buf.as_mut_ptr(), buf.len()) };
        buf.truncate(n);
        (n > 0).then_some(buf)
    }
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        let mut pubk = vec![0u8; 65];
        let mut rep = vec![0u8; 2048];
        let mut len = rep.len();
        let rc = unsafe { unseal_bio_create(pubk.as_mut_ptr(), rep.as_mut_ptr(), &mut len) };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("Touch ID key creation failed ({rc})")));
        }
        rep.truncate(len);
        Ok((rep, pubk))
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        if peer_pub.len() != 65 {
            return Err(PlatformError::Other("peer public key must be 65 bytes".into()));
        }
        let reason = CString::new(reason.replace('\0', "")).expect("no NUL");
        let mut out = Zeroizing::new([0u8; 32]);
        let rc = unsafe { unseal_bio_ecdh(handle.as_ptr(), handle.len(), peer_pub.as_ptr(), reason.as_ptr(), prompt, out.as_mut_ptr()) };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("Touch ID was cancelled or failed ({rc})")));
        }
        Ok(out)
    }
    fn cancel(&self, prompt: u64) {
        unsafe { unseal_bio_cancel(prompt) }
    }
}

/// Touch ID or the login password of this Mac.
pub struct OwnerDialog;

impl OwnerCheck for OwnerDialog {
    fn confirm(&self, reason: &str) -> Result<(), PlatformError> {
        let reason = CString::new(reason.replace('\0', "")).expect("no NUL");
        match unsafe { unseal_owner_confirm(reason.as_ptr()) } {
            0 => Ok(()),
            // LAError.passcodeNotSet
            -5 => Err(PlatformError::Unavailable("this Mac has no login password, set one in System Settings".into())),
            rc => Err(PlatformError::Unavailable(format!("not confirmed on this Mac ({rc})"))),
        }
    }
}
