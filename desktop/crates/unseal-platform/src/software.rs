//! A P-256 key without a chip.
use p256::{
    ecdh::diffie_hellman,
    elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint},
    EncodedPoint, PublicKey, SecretKey,
};
use zeroize::Zeroizing;

use crate::{HardwareKey, HardwareKeyMode, PlatformError};

/// FALLBACK/TEST: the handle IS the scalar, which the caller keeps in the key store. The mode says where that is.
pub struct SoftwareKey(pub HardwareKeyMode);

impl HardwareKey for SoftwareKey {
    fn mode(&self) -> HardwareKeyMode {
        self.0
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
