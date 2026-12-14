use p256::{
    ecdh::diffie_hellman,
    elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint},
    EncodedPoint, PublicKey, SecretKey,
};
use unseal_platform::{HardwareKey, HardwareKeyMode, PlatformError};
use zeroize::Zeroizing;

extern "C" {
    fn unseal_se_available() -> i32;
    fn unseal_se_create(out_pub: *mut u8, out_rep: *mut u8, rep_len: *mut usize) -> i32;
    fn unseal_se_public(rep: *const u8, rep_len: usize, out_pub: *mut u8) -> i32;
    fn unseal_se_ecdh(rep: *const u8, rep_len: usize, peer_pub: *const u8, out_x: *mut u8) -> i32;
}

pub struct SecureEnclaveKey;

impl SecureEnclaveKey {
    /// Probe: availability + create + restore from dataRepresentation + ECDH vs software key.
    pub fn probe() -> Result<(), PlatformError> {
        if unsafe { unseal_se_available() } != 1 {
            return Err(PlatformError::Unavailable("SecureEnclave.isAvailable == false".into()));
        }
        let k = SecureEnclaveKey;
        let (h, pubk) = k.create()?;
        let peer = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let peer_pub = peer.public_key().to_encoded_point(false);
        let z = k.ecdh(&h, peer_pub.as_bytes())?;
        let se_pub = PublicKey::from_sec1_bytes(&pubk).map_err(|e| PlatformError::Other(e.to_string()))?;
        let z2 = diffie_hellman(peer.to_nonzero_scalar(), se_pub.as_affine());
        if z2.raw_secret_bytes().as_slice() != z.as_slice() {
            return Err(PlatformError::Other("SE ECDH differs from software ECDH".into()));
        }
        Ok(())
    }
}

impl HardwareKey for SecureEnclaveKey {
    fn mode(&self) -> HardwareKeyMode {
        HardwareKeyMode::SecureEnclave
    }
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        let mut pubk = [0u8; 65];
        let mut rep = vec![0u8; 1024];
        let mut len = rep.len();
        let rc = unsafe { unseal_se_create(pubk.as_mut_ptr(), rep.as_mut_ptr(), &mut len) };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("SecureEnclave key creation failed ({rc})")));
        }
        rep.truncate(len);
        Ok((rep, pubk.to_vec()))
    }
    fn public(&self, handle: &[u8]) -> Result<Vec<u8>, PlatformError> {
        let mut pubk = [0u8; 65];
        let rc = unsafe { unseal_se_public(handle.as_ptr(), handle.len(), pubk.as_mut_ptr()) };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("SecureEnclave key restore failed ({rc})")));
        }
        Ok(pubk.to_vec())
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8]) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        if peer_pub.len() != 65 {
            return Err(PlatformError::Other("peer public key must be 65 bytes".into()));
        }
        let mut out = Zeroizing::new([0u8; 32]);
        let rc = unsafe { unseal_se_ecdh(handle.as_ptr(), handle.len(), peer_pub.as_ptr(), out.as_mut_ptr()) };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("SecureEnclave ECDH failed ({rc})")));
        }
        Ok(out)
    }
}

/// FALLBACK/DEV: software P-256 key; the handle IS the scalar (stored in the Keychain by the caller).
pub struct KeychainFallbackKey;

impl HardwareKey for KeychainFallbackKey {
    fn mode(&self) -> HardwareKeyMode {
        HardwareKeyMode::KeychainFallback
    }
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        let sk = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let pubk = sk.public_key().to_encoded_point(false).as_bytes().to_vec();
        Ok((sk.to_bytes().to_vec(), pubk))
    }
    fn public(&self, handle: &[u8]) -> Result<Vec<u8>, PlatformError> {
        let sk = SecretKey::from_slice(handle).map_err(|e| PlatformError::Other(e.to_string()))?;
        Ok(sk.public_key().to_encoded_point(false).as_bytes().to_vec())
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8]) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        let sk = SecretKey::from_slice(handle).map_err(|e| PlatformError::Other(e.to_string()))?;
        let ep = EncodedPoint::from_bytes(peer_pub).map_err(|e| PlatformError::Other(e.to_string()))?;
        let pk: Option<PublicKey> = PublicKey::from_encoded_point(&ep).into();
        let pk = pk.ok_or_else(|| PlatformError::Other("bad peer public key".into()))?;
        let z = diffie_hellman(sk.to_nonzero_scalar(), pk.as_affine());
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(z.raw_secret_bytes());
        Ok(out)
    }
}
