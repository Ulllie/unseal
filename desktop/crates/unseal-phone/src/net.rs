use std::{net::IpAddr, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{tcp::OwnedWriteHalf, TcpStream},
    sync::mpsc,
};
use unseal_proto::FrameDecoder;

pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_CONNECTIONS: usize = 5;
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Wait after a failed `accept` (usually: out of file descriptors) instead of spinning or giving up.
pub const ACCEPT_RETRY: Duration = Duration::from_millis(200);

/// Only private / link-local / ULA peers. Loopback only when explicitly allowed (dev/tests).
pub fn peer_allowed(ip: IpAddr, allow_loopback: bool) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || (allow_loopback && a.is_loopback()),
        IpAddr::V6(a) => {
            let s = a.segments();
            (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xfe00) == 0xfc00 || (allow_loopback && a.is_loopback())
        }
    }
}

/// Local addresses to put in the QR (private/link-local/ULA, with `%iface` for link-local v6).
pub fn local_addrs() -> Vec<String> {
    let mut out = vec![];
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            if i.is_loopback() {
                continue;
            }
            let ip = i.ip();
            if !peer_allowed(ip, false) {
                continue;
            }
            match ip {
                IpAddr::V4(a) => out.push(a.to_string()),
                IpAddr::V6(a) => {
                    if (a.segments()[0] & 0xffc0) == 0xfe80 {
                        out.push(format!("{a}%{}", i.name));
                    } else {
                        out.push(a.to_string());
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whole Noise frames from a connection. Dropping it closes the reading half, so the socket never
/// outlives the code that handles it, whatever the peer does.
pub struct Reader {
    rx: mpsc::Receiver<Vec<u8>>,
    task: tokio::task::JoinHandle<()>,
}
impl Reader {
    pub async fn recv(&mut self) -> Option<Vec<u8>> {
        self.rx.recv().await
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Frame reader task: pushes whole Noise frames (u16 length prefixed) into a channel.
pub fn spawn_reader(mut rd: tokio::net::tcp::OwnedReadHalf) -> Reader {
    let (tx, rx) = mpsc::channel(8);
    let task = tokio::spawn(async move {
        let dec = FrameDecoder::new();
        let mut buf = [0u8; 4096];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    dec.push(buf[..n].to_vec());
                    while let Some(f) = dec.next_frame() {
                        if tx.send(f).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    });
    Reader { rx, task }
}

pub async fn write_frame(wr: &mut OwnedWriteHalf, payload: Vec<u8>) -> std::io::Result<()> {
    let f = unseal_proto::frame_encode(payload).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    // a peer that does not read must not hold the connection open
    tokio::time::timeout(WRITE_TIMEOUT, wr.write_all(&f)).await.map_err(|_| std::io::ErrorKind::TimedOut)?
}

pub fn split(s: TcpStream) -> (tokio::net::tcp::OwnedReadHalf, OwnedWriteHalf) {
    let _ = s.set_nodelay(true);
    s.into_split()
}
