//! The listening end of `unseal_localipc`: a Unix socket or a named pipe, open to this user only.
use std::io;

use tokio::io::{AsyncRead, AsyncWrite};
use unseal_localipc::{data_dir, Endpoint};
use unseal_platform::files;

use crate::os::Peer;

#[cfg(unix)]
pub use unix::Listener;
#[cfg(windows)]
pub use windows::Listener;

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

pub struct Connection {
    pub stream: Box<dyn Stream>,
    /// For `os::browser_behind`.
    pub peer: Peer,
}

#[cfg(unix)]
mod unix {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};

    use tokio::net::UnixListener;

    use super::*;

    pub struct Listener(UnixListener);

    impl Listener {
        /// Fails with `AddrInUse` if another agent listens already.
        pub fn bind(at: Endpoint) -> io::Result<Self> {
            files::private_dir(&data_dir())?;
            if unseal_localipc::connect(at).is_ok() {
                return Err(io::ErrorKind::AddrInUse.into());
            }
            let path = at.address();
            let _ = std::fs::remove_file(&path);
            let l = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self(l))
        }

        pub async fn accept(&mut self) -> io::Result<Connection> {
            let (s, _) = self.0.accept().await?;
            // SAFETY: no arguments, cannot fail.
            if s.peer_cred()?.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "foreign uid"));
            }
            Ok(Connection { peer: s.as_raw_fd(), stream: Box::new(s) })
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::{ffi::OsString, os::windows::io::AsRawHandle};

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    use super::*;
    use crate::os::{pipe_client, OnlyThisUser};

    /// A named pipe serves one client; the next one waits for the next instance.
    pub struct Listener {
        name: OsString,
        access: OnlyThisUser,
        next: NamedPipeServer,
    }

    impl Listener {
        /// Fails with `AddrInUse` if another agent listens already.
        pub fn bind(at: Endpoint) -> io::Result<Self> {
            files::private_dir(&data_dir())?;
            let (name, access) = (at.address().into_os_string(), OnlyThisUser::new()?);
            let next = Self::instance(&name, &access, true).map_err(|e| if e.kind() == io::ErrorKind::PermissionDenied { io::ErrorKind::AddrInUse.into() } else { e })?;
            Ok(Self { name, access, next })
        }

        fn instance(name: &OsString, access: &OnlyThisUser, first: bool) -> io::Result<NamedPipeServer> {
            let mut o = ServerOptions::new();
            o.first_pipe_instance(first).reject_remote_clients(true);
            // SAFETY: `access` holds valid security attributes for the duration of the call.
            access.with(|attributes| unsafe { o.create_with_security_attributes_raw(name, attributes) })
        }

        pub async fn accept(&mut self) -> io::Result<Connection> {
            self.next.connect().await?;
            let s = std::mem::replace(&mut self.next, Self::instance(&self.name, &self.access, false)?);
            Ok(Connection { peer: pipe_client(s.as_raw_handle())?, stream: Box::new(s) })
        }
    }
}
