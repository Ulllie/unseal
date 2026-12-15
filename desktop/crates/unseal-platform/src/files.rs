//! Files only this user may read.
use std::{
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use zeroize::Zeroizing;

use crate::{PlatformError, SecureKeyStore};

/// Creates the folder if needed and closes it to other users. On Windows the folder is inside the profile
/// of the user, which is closed to others already.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// A new file; fails if there is one.
pub fn create_private(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// DEV/TEST ONLY: plain files in a directory. Never selected silently (explicit flag), shown in About.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: PathBuf) -> io::Result<Self> {
        private_dir(&dir)?;
        Ok(Self { dir })
    }
    fn path(&self, name: &str) -> PathBuf {
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        self.dir.join(safe)
    }
}

fn other(e: io::Error) -> PlatformError {
    PlatformError::Other(e.to_string())
}

impl SecureKeyStore for FileStore {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
        match std::fs::read(self.path(name)) {
            Ok(v) => Ok(Some(Zeroizing::new(v))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(other(e)),
        }
    }
    fn put(&self, name: &str, value: &[u8]) -> Result<(), PlatformError> {
        let p = self.path(name);
        let tmp = p.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        io::Write::write_all(&mut create_private(&tmp).map_err(other)?, value).map_err(other)?;
        std::fs::rename(&tmp, &p).map_err(other)
    }
    fn delete(&self, name: &str) -> Result<(), PlatformError> {
        match std::fs::remove_file(self.path(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(other(e)),
        }
    }
}
