use std::{
    collections::VecDeque,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use socket2::{Domain, Socket, Type};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{tcp::OwnedWriteHalf, TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use unseal_proto::{FrameDecoder, NoiseSession};

pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Open sessions of the paired phone.
pub const MAX_CONNECTIONS: usize = 5;
/// Connections that have not proved yet that they are the phone.
const MAX_STRANGERS: usize = 32;
const MAX_STRANGERS_PER_PEER: usize = 4;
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

/// A free port for IPv6 and IPv4 at once. Windows gives an IPv6 socket no IPv4 connections unless told to.
pub fn listen() -> std::io::Result<TcpListener> {
    let open = |domain, addr: SocketAddr| {
        let s = Socket::new(domain, Type::STREAM, None)?;
        if addr.is_ipv6() {
            s.set_only_v6(false)?;
        }
        s.set_nonblocking(true)?;
        s.bind(&addr.into())?;
        s.listen(128)?;
        TcpListener::from_std(s.into())
    };
    open(Domain::IPV6, (Ipv6Addr::UNSPECIFIED, 0).into()).or_else(|_| open(Domain::IPV4, (Ipv4Addr::UNSPECIFIED, 0).into()))
}

/// Connections before the end of their handshake. Anyone on the network can open them, so a new one is
/// never turned away: it takes the place of the oldest, first of all of one from the same address.
/// The phone finishes its handshake within milliseconds and is not affected.
#[derive(Default)]
pub struct Strangers(Mutex<VecDeque<(IpAddr, CancellationToken)>>);

pub struct Stranger {
    list: Arc<Strangers>,
    token: CancellationToken,
}
impl Drop for Stranger {
    fn drop(&mut self) {
        self.token.cancel(); // marks the own entry
        self.list.0.lock().unwrap().retain(|(_, t)| !t.is_cancelled());
    }
}

impl Strangers {
    pub fn admit(self: &Arc<Self>, ip: IpAddr) -> Stranger {
        let token = CancellationToken::new();
        let mut l = self.0.lock().unwrap();
        let same = l.iter().filter(|(i, _)| *i == ip).count();
        let evicted = if same >= MAX_STRANGERS_PER_PEER {
            l.iter().position(|(i, _)| *i == ip)
        } else {
            (l.len() >= MAX_STRANGERS).then_some(0)
        };
        if let Some((_, t)) = evicted.and_then(|i| l.remove(i)) {
            t.cancel();
        }
        l.push_back((ip, token.clone()));
        Stranger { list: self.clone(), token }
    }
}

/// A connection whose other end knows the secret of the handshake.
pub struct Channel {
    pub noise: NoiseSession,
    pub rx: Reader,
    pub wr: OwnedWriteHalf,
}

/// Responder side of the handshake. `known` checks the static key of the peer before it gets an answer;
/// its error code is sent back.
pub async fn handshake(stream: TcpStream, stranger: Stranger, noise: NoiseSession, known: impl Fn(Option<Vec<u8>>) -> Result<(), &'static str>) -> Result<Channel, String> {
    let work = async {
        let (rd, mut wr) = split(stream);
        let mut rx = spawn_reader(rd);
        let m1 = rx.recv().await.ok_or("closed")?;
        noise.read_handshake(m1).map_err(|e| e.to_string())?;
        if let Err(code) = known(noise.remote_static_public()) {
            if let Ok(f) = unseal_proto::encode_prehandshake_error(code.into()) {
                let _ = wr.write_all(&f).await;
            }
            return Err(code.to_string());
        }
        write_frame(&mut wr, noise.write_handshake().map_err(|e| e.to_string())?).await.map_err(|e| e.to_string())?;
        Ok(Channel { noise, rx, wr })
    };
    tokio::select! {
        r = tokio::time::timeout(HANDSHAKE_TIMEOUT, work) => r.map_err(|_| "handshake timeout")?,
        _ = stranger.token.cancelled() => Err("too many connections".into()),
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
                        // interface names of Windows are long, and one per virtual adapter makes the QR code dense
                        if cfg!(windows) {
                            continue;
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_port_for_both_families() {
        let l = listen().unwrap();
        let port = l.local_addr().unwrap().port();
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        let (_, peer) = l.accept().await.unwrap();
        assert!(peer_allowed(peer.ip(), true) && !peer_allowed(peer.ip(), false));
    }

    #[test]
    fn newcomers_replace_the_oldest() {
        let s = Arc::new(Strangers::default());
        let ip = |n: u8| IpAddr::from([10, 0, 0, n]);
        let first = s.admit(ip(1));
        let noisy: Vec<_> = (0..20).map(|_| s.admit(ip(2))).collect();
        assert_eq!(noisy.iter().filter(|n| !n.token.is_cancelled()).count(), MAX_STRANGERS_PER_PEER);
        assert!(!first.token.is_cancelled(), "one address cannot push out another");
        assert!(!noisy[19].token.is_cancelled());
        let crowd: Vec<_> = (10..10 + MAX_STRANGERS as u8).map(|n| s.admit(ip(n))).collect();
        assert!(first.token.is_cancelled());
        assert_eq!(s.0.lock().unwrap().len(), MAX_STRANGERS);
        drop((first, noisy, crowd));
        assert!(s.0.lock().unwrap().is_empty());
    }
}
