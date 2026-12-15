use std::{io, os::unix::net::UnixStream, path::PathBuf};

use crate::{data_dir, Endpoint};

pub type Reader = UnixStream;
pub type Writer = UnixStream;

impl Endpoint {
    /// Names in the data folder of users: never rename.
    pub fn address(self) -> PathBuf {
        data_dir().join(match self {
            Endpoint::Browser => "ipc.sock",
            Endpoint::Control => "ctl.sock",
        })
    }
}

/// The folder of the socket is closed to other users, so whoever listens there is the user.
pub fn connect(to: Endpoint) -> io::Result<(Reader, Writer)> {
    let s = UnixStream::connect(to.address())?;
    Ok((s.try_clone()?, s))
}
