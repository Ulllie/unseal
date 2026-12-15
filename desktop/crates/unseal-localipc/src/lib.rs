//! nm-host <-> agent protocol over a Unix domain socket or, on Windows, a named pipe.
//!
//! Frame = `u32be(len) || payload`, payload max 1 MiB (same cap as Native Messaging host->browser).
//! 1. host -> agent: `Hello` (JSON)
//! 2. agent -> host: `HelloAck` (JSON)
//! 3. both directions: raw Native Messaging JSON texts, relayed verbatim.
use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const MAX_FRAME: usize = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    /// argv[1..] the browser passed to the host (origin or manifest path + extension id)
    pub args: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HelloAck {
    pub ok: bool,
    pub id: i32,
    #[serde(default)]
    pub error: Option<String>,
}

pub fn write_frame<W: Write>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    w.write_all(&(payload.len() as u32).to_be_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

/// `Ok(None)` on clean EOF.
pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// Native Messaging framing (browser <-> host): u32 NATIVE-endian length + JSON.
pub fn nm_read<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "native message too large"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

pub fn nm_write<W: Write>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "native message too large"));
    }
    w.write_all(&(payload.len() as u32).to_ne_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

/// Where Unseal keeps its files. `UNSEAL_DATA_DIR` overrides (tests, dev).
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("UNSEAL_DATA_DIR") {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Unseal");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/Unseal");
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("unseal")
}

/// What the agent listens on.
#[derive(Clone, Copy, Debug)]
pub enum Endpoint {
    /// For `unseal-nm-host`.
    Browser,
    /// For `unseal-agent ctl`.
    Control,
}

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{connect, Reader, Writer};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{connect, exe_of, Reader, Writer};
