//! DEV ONLY phone emulator. Software P_unlock; state file holds private keys in clear.
use std::{collections::HashMap, net::SocketAddr, path::Path, time::Duration};

use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpStream};
use unseal_proto::{FrameDecoder, Message, NoiseMode, NoiseSession};

#[derive(Serialize, Deserialize, Clone)]
pub struct DesktopRec {
    pub name: String,
    pub d_static_pub: String,
    pub psk_lt: String,
    pub k_disc: String,
}

fn ios() -> String {
    "ios".into()
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SimPhone {
    pub phone_id: String,
    pub name: String,
    #[serde(default = "ios")]
    pub platform: String,
    pub p_static_priv: String,
    pub p_unlock_priv: String, // SOFTWARE KEY: dev only
    pub desktops: HashMap<String, DesktopRec>, // desktop_id hex -> rec
}

impl SimPhone {
    pub fn new(name: &str) -> Self {
        let kp = unseal_proto::generate_static_keypair();
        let sk = SecretKey::random(&mut rand_core::OsRng);
        Self { phone_id: hex::encode(unseal_proto::random_bytes(16)), name: name.into(), platform: ios(), p_static_priv: hex::encode(kp.private_key), p_unlock_priv: hex::encode(sk.to_bytes()), desktops: HashMap::new() }
    }
    pub fn load_or_create(path: &Path, name: &str) -> Self {
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).expect("bad state file"),
            Err(_) => Self::new(name),
        }
    }
    pub fn save(&self, path: &Path) {
        std::fs::write(path, serde_json::to_vec_pretty(self).unwrap()).unwrap();
    }
    fn sk(&self) -> SecretKey {
        SecretKey::from_slice(&hex::decode(&self.p_unlock_priv).unwrap()).unwrap()
    }
    pub fn p_unlock_pub(&self) -> Vec<u8> {
        self.sk().public_key().to_encoded_point(false).as_bytes().to_vec()
    }
}

async fn read_frame(s: &mut TcpStream, dec: &FrameDecoder) -> Result<Vec<u8>, String> {
    loop {
        if let Some(f) = dec.next_frame() {
            return Ok(f);
        }
        let mut buf = [0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(60), s.read(&mut buf)).await.map_err(|_| "read timeout")?.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed".into());
        }
        dec.push(buf[..n].to_vec());
    }
}

async fn send_msg(s: &mut TcpStream, noise: &NoiseSession, m: Message) -> Result<(), String> {
    let f = unseal_proto::frame_encode(noise.seal_message(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    s.write_all(&f).await.map_err(|e| e.to_string())
}

async fn recv_msg(s: &mut TcpStream, noise: &NoiseSession, dec: &FrameDecoder) -> Result<Message, String> {
    noise.open_message(read_frame(s, dec).await?).map_err(|e| e.to_string())
}

async fn handshake(s: &mut TcpStream, noise: &NoiseSession, dec: &FrameDecoder) -> Result<(), String> {
    let m1 = unseal_proto::frame_encode(noise.write_handshake().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    s.write_all(&m1).await.map_err(|e| e.to_string())?;
    let m2 = tokio::time::timeout(Duration::from_secs(3), read_frame(s, dec)).await.map_err(|_| "handshake timeout")??;
    if let Some(code) = unseal_proto::decode_prehandshake_error(m2.clone()) {
        return Err(format!("pre-handshake error: {code}"));
    }
    noise.read_handshake(m2).map_err(|e| e.to_string())
}

async fn connect_any(addrs: &[String], port: u16) -> Result<TcpStream, String> {
    let mut last = "no addresses".to_string();
    for a in addrs {
        // fe80::1%en0 : tokio needs a scope id; strip and use plain parse for IPv4 / global
        let host = a.split('%').next().unwrap();
        let sa: SocketAddr = match host.parse::<std::net::IpAddr>() {
            Ok(ip) => SocketAddr::new(ip, port),
            Err(_) => continue,
        };
        if a.contains('%') {
            continue; // link-local with scope: not supported by the simulator
        }
        match tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(sa)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "connect timeout".into(),
        }
    }
    Err(last)
}

impl SimPhone {
    /// Pair using a QR string. `confirm(sas)` decides whether the codes match.
    pub async fn pair(&mut self, qr: &str, confirm: impl FnOnce(&str) -> bool) -> Result<String, String> {
        let q = unseal_proto::qr_decode(qr.to_string()).map_err(|e| e.to_string())?;
        if unseal_proto::qr_is_expired(q.clone(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()) {
            return Err("qr expired".into());
        }
        let mut s = connect_any(&q.addrs, q.port).await?;
        let noise = NoiseSession::new_initiator(NoiseMode::Pair, hex::decode(&self.p_static_priv).unwrap(), q.d_static_pub.clone(), q.psk_qr.clone()).map_err(|e| e.to_string())?;
        let dec = FrameDecoder::new();
        handshake(&mut s, &noise, &dec).await?;
        send_msg(&mut s, &noise, Message::Hello { proto: 1, app: "phone-sim".into(), platform: self.platform.clone() }).await?;
        match recv_msg(&mut s, &noise, &dec).await? {
            Message::HelloAck { .. } => {}
            m => return Err(format!("unexpected {m:?}")),
        }
        send_msg(&mut s, &noise, Message::PairReq { phone_id: hex::decode(&self.phone_id).unwrap(), name: self.name.clone(), p_unlock: self.p_unlock_pub() }).await?;
        let sas = noise.sas().map_err(|e| e.to_string())?;
        if !confirm(&sas) {
            send_msg(&mut s, &noise, Message::PairCancel).await?;
            return Err("cancelled".into());
        }
        send_msg(&mut s, &noise, Message::PairConfirm).await?;
        match recv_msg(&mut s, &noise, &dec).await? {
            Message::PairAccept { desktop_id, name, psk_lt, k_disc } => {
                self.desktops.insert(hex::encode(&desktop_id), DesktopRec { name, d_static_pub: hex::encode(&q.d_static_pub), psk_lt: hex::encode(psk_lt), k_disc: hex::encode(k_disc) });
                Ok(sas)
            }
            Message::PairReject { reason } => Err(format!("rejected: {reason}")),
            m => Err(format!("unexpected {m:?}")),
        }
    }

    /// Connect to a desktop session listener and answer the pending requests.
    /// `approve = false` sends `deny`. Returns the `result` statuses (or "denied").
    pub async fn unlock(&self, desktop_id_hex: &str, addr: SocketAddr, approve: bool, wait_for_pending: Duration) -> Result<Vec<String>, String> {
        let d = self.desktops.get(desktop_id_hex).ok_or("not paired with that desktop")?;
        let desktop_id = hex::decode(desktop_id_hex).unwrap();
        let mut s = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr)).await.map_err(|_| "connect timeout")?.map_err(|e| e.to_string())?;
        let noise = NoiseSession::new_initiator(NoiseMode::Session, hex::decode(&self.p_static_priv).unwrap(), hex::decode(&d.d_static_pub).unwrap(), hex::decode(&d.psk_lt).unwrap()).map_err(|e| e.to_string())?;
        let dec = FrameDecoder::new();
        handshake(&mut s, &noise, &dec).await?;
        send_msg(&mut s, &noise, Message::Hello { proto: 1, app: "phone-sim".into(), platform: self.platform.clone() }).await?;
        match recv_msg(&mut s, &noise, &dec).await? {
            Message::HelloAck { .. } => {}
            m => return Err(format!("unexpected {m:?}")),
        }
        send_msg(&mut s, &noise, Message::GetPending).await?;
        let deadline = tokio::time::Instant::now() + wait_for_pending;
        let reqs = loop {
            match tokio::time::timeout_at(deadline, recv_msg(&mut s, &noise, &dec)).await {
                Err(_) => return Err("no pending request".into()),
                Ok(m) => match m? {
                    Message::Pending { reqs } if !reqs.is_empty() => break reqs,
                    Message::Pending { .. } => continue,
                    m => return Err(format!("unexpected {m:?}")),
                },
            }
        };
        let mut out = vec![];
        let sk = self.sk();
        let phone_id = hex::decode(&self.phone_id).unwrap();
        let p_pub = self.p_unlock_pub();
        for r in reqs {
            if !approve {
                send_msg(&mut s, &noise, Message::Deny { rid: r.rid.clone() }).await?;
                out.push("denied".into());
                continue;
            }
            let epk = PublicKey::from_sec1_bytes(&r.e_pub).map_err(|e| e.to_string())?;
            let z = diffie_hellman(sk.to_nonzero_scalar(), epk.as_affine());
            let share = unseal_proto::phone_share(z.raw_secret_bytes().to_vec(), r.slot_id.clone(), desktop_id.clone(), phone_id.clone(), p_pub.clone(), r.e_pub.clone()).map_err(|e| e.to_string())?;
            send_msg(&mut s, &noise, Message::Approve { rid: r.rid.clone(), share }).await?;
            loop {
                match recv_msg(&mut s, &noise, &dec).await? {
                    Message::Result { status, .. } => { out.push(status); break; }
                    Message::Pending { .. } => continue,
                    m => return Err(format!("unexpected {m:?}")),
                }
            }
        }
        Ok(out)
    }

    /// Open a session and keep it.
    pub async fn hold(&self, desktop_id_hex: &str, addr: SocketAddr) -> Result<Held, String> {
        let d = self.desktops.get(desktop_id_hex).ok_or("not paired")?.clone();
        let mut s = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
        let noise = NoiseSession::new_initiator(NoiseMode::Session, hex::decode(&self.p_static_priv).unwrap(), hex::decode(&d.d_static_pub).unwrap(), hex::decode(&d.psk_lt).unwrap()).map_err(|e| e.to_string())?;
        let dec = FrameDecoder::new();
        handshake(&mut s, &noise, &dec).await?;
        send_msg(&mut s, &noise, Message::Hello { proto: 1, app: "phone-sim".into(), platform: self.platform.clone() }).await?;
        recv_msg(&mut s, &noise, &dec).await?;
        Ok(Held { s, noise, dec })
    }

    pub async fn unpair_from(&mut self, desktop_id_hex: &str, addr: SocketAddr) -> Result<(), String> {
        let _ = self.hold(desktop_id_hex, addr).await?.unpair().await;
        self.desktops.remove(desktop_id_hex);
        Ok(())
    }
}

pub struct Held {
    s: TcpStream,
    noise: NoiseSession,
    dec: FrameDecoder,
}

impl Held {
    /// `Err`: the Mac had already closed the session. After an accepted `unpair` it closes it as well.
    pub async fn unpair(mut self) -> Result<(), String> {
        if let Ok(r) = tokio::time::timeout(Duration::from_millis(100), recv_msg(&mut self.s, &self.noise, &self.dec)).await {
            r?;
        }
        send_msg(&mut self.s, &self.noise, Message::Unpair).await
    }
}
