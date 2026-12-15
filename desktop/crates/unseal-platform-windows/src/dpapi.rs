//! Small secrets as files that only this user of this PC can decrypt.
use std::path::PathBuf;

use unseal_platform::{FileStore, PlatformError, SecureKeyStore};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
    },
};
use zeroize::{Zeroize, Zeroizing};

use crate::other;

pub struct DpapiStore(FileStore);

impl DpapiStore {
    pub fn new(dir: PathBuf) -> Result<Self, PlatformError> {
        FileStore::new(dir).map(Self).map_err(other)
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
}

/// Binds the data to its name, so that one file cannot take the place of another.
fn purpose(name: &str) -> Vec<u8> {
    format!("unseal/{name}").into_bytes()
}

/// Copies what Windows has allocated, wipes it and gives it back.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    let mem = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
    let copy = Zeroizing::new(mem.to_vec());
    mem.zeroize();
    LocalFree(Some(HLOCAL(out.pbData.cast())));
    copy
}

impl SecureKeyStore for DpapiStore {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
        let Some(sealed) = self.0.get(name)? else { return Ok(None) };
        let purpose = purpose(name);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the inputs live during the call; `out` is freed by `take`.
        unsafe {
            CryptUnprotectData(&blob(&sealed), None, Some(&blob(&purpose)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).map_err(|e| other(format!("{name} cannot be decrypted: {e}")))?;
            Ok(Some(take(out)))
        }
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError> {
        let purpose = purpose(name);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as above.
        let sealed = unsafe {
            CryptProtectData(&blob(value), PCWSTR::null(), Some(&blob(&purpose)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).map_err(other)?;
            take(out)
        };
        self.0.put(name, &sealed)
    }
    fn delete(&self, name: &str) -> Result<(), PlatformError> {
        self.0.delete(name)
    }
}
