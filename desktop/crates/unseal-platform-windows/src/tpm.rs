//! A P-256 key inside the TPM, through the Platform Crypto Provider of Windows. The handle is the name of the key.
use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use unseal_platform::{HardwareKey, HardwareKeyMode, PlatformError};
use windows::{
    core::{Owned, HSTRING},
    Win32::Security::{
        Cryptography::{
            NCryptCreatePersistedKey, NCryptDeleteKey, NCryptDeriveKey, NCryptExportKey, NCryptFinalizeKey, NCryptFreeObject, NCryptImportKey, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSecretAgreement, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDH_P256_ALGORITHM,
            BCRYPT_ECDH_PUBLIC_P256_MAGIC, BCRYPT_KDF_RAW_SECRET, CERT_KEY_SPEC, MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCRYPT_SECRET_HANDLE, NCRYPT_SILENT_FLAG,
        },
    },
};
use zeroize::{Zeroize, Zeroizing};

use crate::other;

pub struct TpmKey;

fn failed(what: &str, e: windows::core::Error) -> PlatformError {
    PlatformError::Unavailable(format!("{what}: {e}"))
}

fn provider() -> Result<Owned<NCRYPT_PROV_HANDLE>, PlatformError> {
    let mut h = NCRYPT_PROV_HANDLE::default();
    // SAFETY: out pointer to a local; the handle has one owner.
    unsafe {
        NCryptOpenStorageProvider(&mut h, MS_PLATFORM_CRYPTO_PROVIDER, 0).map_err(|e| failed("no TPM", e))?;
        Ok(Owned::new(h))
    }
}

fn open(p: &NCRYPT_PROV_HANDLE, handle: &[u8]) -> Result<Owned<NCRYPT_KEY_HANDLE>, PlatformError> {
    let name = std::str::from_utf8(handle).map_err(other)?;
    let mut k = NCRYPT_KEY_HANDLE::default();
    // SAFETY: as above.
    unsafe {
        NCryptOpenKey(*p, &mut k, &HSTRING::from(name), CERT_KEY_SPEC(0), NCRYPT_SILENT_FLAG).map_err(|e| failed("the key is not in the TPM", e))?;
        Ok(Owned::new(k))
    }
}

/// magic, length of a coordinate, X, Y  ->  04, X, Y
fn export(k: &NCRYPT_KEY_HANDLE) -> Result<Vec<u8>, PlatformError> {
    let (mut blob, mut n) = ([0u8; 256], 0);
    // SAFETY: the buffer carries its length.
    unsafe { NCryptExportKey(*k, None, BCRYPT_ECCPUBLIC_BLOB, None, Some(&mut blob), &mut n, NCRYPT_SILENT_FLAG) }.map_err(|e| failed("the public key cannot be read", e))?;
    if n != 72 {
        return Err(PlatformError::Other("the TPM returned a key of another kind".into()));
    }
    let mut out = vec![4];
    out.extend_from_slice(&blob[8..72]);
    Ok(out)
}

impl TpmKey {
    /// Does the TPM compute the same secret as software does? The key made for that is deleted.
    pub fn probe() -> Result<(), PlatformError> {
        let (handle, public) = TpmKey.create()?;
        let peer = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let z = TpmKey.ecdh(&handle, peer.public_key().to_encoded_point(false).as_bytes());
        TpmKey::delete(&handle);
        let ours = diffie_hellman(peer.to_nonzero_scalar(), PublicKey::from_sec1_bytes(&public).map_err(other)?.as_affine());
        if ours.raw_secret_bytes().as_slice() != z?.as_slice() {
            return Err(PlatformError::Other("the TPM computes another secret than software".into()));
        }
        Ok(())
    }

    pub(crate) fn delete(handle: &[u8]) {
        let Ok(p) = provider() else { return };
        if let Ok(k) = open(&p, handle) {
            // SAFETY: deleting frees the handle too, so it must not be freed again.
            if unsafe { NCryptDeleteKey(*k, 0) }.is_ok() {
                std::mem::forget(k);
            }
        }
    }
}

impl HardwareKey for TpmKey {
    fn mode(&self) -> HardwareKeyMode {
        HardwareKeyMode::Tpm
    }

    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        let p = provider()?;
        let mut id = [0u8; 8];
        getrandom::getrandom(&mut id).map_err(other)?;
        let name = format!("unseal-{}", id.map(|b| format!("{b:02x}")).concat());
        let mut k = NCRYPT_KEY_HANDLE::default();
        // SAFETY: out pointer to a local; the handle has one owner.
        let k = unsafe {
            NCryptCreatePersistedKey(*p, &mut k, BCRYPT_ECDH_P256_ALGORITHM, &HSTRING::from(&name), CERT_KEY_SPEC(0), NCRYPT_FLAGS(0)).map_err(|e| failed("the TPM makes no P-256 key", e))?;
            let k = Owned::new(k);
            NCryptFinalizeKey(*k, NCRYPT_SILENT_FLAG).map_err(|e| failed("the TPM makes no P-256 key", e))?;
            k
        };
        let public = export(&k)?;
        Ok((name.into_bytes(), public))
    }

    fn public(&self, handle: &[u8]) -> Result<Vec<u8>, PlatformError> {
        let p = provider()?;
        let k = open(&p, handle)?;
        export(&k)
    }

    fn ecdh(&self, handle: &[u8], peer_pub: &[u8]) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        // also refuses points that are not on the curve
        let peer = PublicKey::from_sec1_bytes(peer_pub).map_err(other)?.to_encoded_point(false);
        let mut blob = BCRYPT_ECDH_PUBLIC_P256_MAGIC.to_le_bytes().to_vec();
        blob.extend_from_slice(&32u32.to_le_bytes());
        blob.extend_from_slice(&peer.as_bytes()[1..]);

        let p = provider()?;
        let k = open(&p, handle)?;
        let (mut peer, mut secret) = (NCRYPT_KEY_HANDLE::default(), NCRYPT_SECRET_HANDLE::default());
        let (mut out, mut n) = (Zeroizing::new([0u8; 32]), 0);
        // SAFETY: out pointers to locals, buffers carry their length, every handle has one owner.
        unsafe {
            NCryptImportKey(*p, None, BCRYPT_ECCPUBLIC_BLOB, None, &mut peer, &blob, NCRYPT_SILENT_FLAG).map_err(|e| failed("the TPM does not take the public key", e))?;
            let peer = Owned::new(peer);
            NCryptSecretAgreement(*k, *peer, &mut secret, NCRYPT_SILENT_FLAG).map_err(|e| failed("the TPM computes no shared secret", e))?;
            let derived = NCryptDeriveKey(secret, BCRYPT_KDF_RAW_SECRET, None, Some(&mut out[..]), &mut n, 0);
            let _ = NCryptFreeObject(NCRYPT_HANDLE(secret.0));
            derived.map_err(|e| failed("the TPM does not give out the shared secret", e))?;
        }
        if n != 32 {
            out.zeroize();
            return Err(PlatformError::Other(format!("the shared secret has {n} bytes")));
        }
        out.reverse(); // Windows returns it with the lowest byte first
        Ok(out)
    }
}
