use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch, Semaphore},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;
use unseal_core::{Approval, ApproveError, Approver, ApproverKind, Availability, ResultStatus, Storage, UnlockRequest};
use unseal_crypto::Slot;
use unseal_platform::{Discovery, Notifier};
use unseal_proto::{Message, NoiseMode, NoiseSession, PendingRequest};
use zeroize::Zeroizing;

use crate::net::{self, ACCEPT_RETRY, HANDSHAKE_TIMEOUT, IDLE_TIMEOUT, MAX_CONNECTIONS};

pub(crate) enum Resp {
    Share { share: Vec<u8>, result_tx: oneshot::Sender<ResultStatus> },
    Deny,
}

struct PendingEntry {
    req: UnlockRequest,
    slot_id: Vec<u8>,
    e_pub: Vec<u8>,
    tx: Option<oneshot::Sender<Resp>>,
}

struct ListenerHandle {
    task: JoinHandle<()>,
    _adv: Box<dyn Send>,
    port: u16,
}

pub struct PhoneService {
    pub(crate) storage: Arc<Storage>,
    pub(crate) discovery: Arc<dyn Discovery>,
    notifier: Arc<dyn Notifier>,
    pub(crate) allow_loopback: bool,
    pending: Mutex<HashMap<[u8; 16], PendingEntry>>,
    listener: Mutex<Option<ListenerHandle>>,
    version: watch::Sender<u64>,
    conns: Arc<Semaphore>,
    app_version: String,
}

/// Forgets a request however `approve_inner` ends, including when its task is aborted.
struct PendingGuard<'a>(&'a PhoneService, [u8; 16]);
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().remove(&self.1);
        self.0.bump();
        self.0.maybe_close_listener();
    }
}

pub(crate) fn rand_hex8() -> String {
    unseal_core::hex(&unseal_proto::random_bytes(4))
}

impl PhoneService {
    /// `allow_loopback`: dev/tests only (explicit flag in the agent), see `net::peer_allowed`.
    pub fn new(storage: Arc<Storage>, discovery: Arc<dyn Discovery>, notifier: Arc<dyn Notifier>, allow_loopback: bool) -> Arc<Self> {
        Arc::new(Self {
            storage,
            discovery,
            notifier,
            allow_loopback,
            pending: Mutex::new(HashMap::new()),
            listener: Mutex::new(None),
            version: watch::channel(0).0,
            conns: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        })
    }

    pub fn app_version(&self) -> &str {
        &self.app_version
    }

    /// Port of the session listener while open (tests / diagnostics).
    pub fn session_port(&self) -> Option<u16> {
        self.listener.lock().unwrap().as_ref().map(|l| l.port)
    }

    fn bump(&self) {
        self.version.send_modify(|v| *v += 1);
    }

    pub(crate) fn desktop_name(&self) -> String {
        self.storage.identity("Mac").map(|i| i.name).unwrap_or_else(|_| "Mac".into())
    }

    async fn ensure_listener(self: &Arc<Self>) -> Result<(), String> {
        if self.listener.lock().unwrap().is_some() {
            return Ok(());
        }
        let pairing = self.storage.load_pairing().map_err(|e| e.to_string())?.ok_or("no phone paired")?;
        let l = match TcpListener::bind("[::]:0").await {
            Ok(l) => l,
            Err(_) => TcpListener::bind("0.0.0.0:0").await.map_err(|e| e.to_string())?,
        };
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let tag = unseal_proto::session_disc_tag(pairing.k_disc.to_vec(), unseal_core::now_unix());
        let adv = self.discovery.advertise(&rand_hex8(), port, &[("v", "1"), ("t", &tag)]).map_err(|e| e.to_string())?;
        let me = self.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((s, peer)) = l.accept().await else {
                    tokio::time::sleep(ACCEPT_RETRY).await;
                    continue;
                };
                if !net::peer_allowed(peer.ip(), me.allow_loopback) {
                    tracing::debug!(%peer, "rejected non-private peer");
                    continue;
                }
                let Ok(permit) = me.conns.clone().try_acquire_owned() else {
                    tokio::spawn(async move { reject(s, "busy").await });
                    continue;
                };
                let me2 = me.clone();
                tokio::spawn(async move {
                    if let Err(e) = me2.session(s).await {
                        tracing::debug!(error = %e, "phone session ended");
                    }
                    drop(permit);
                });
            }
        });
        let mut g = self.listener.lock().unwrap();
        if g.is_some() {
            task.abort();
        } else {
            tracing::info!(port, "phone listener open (mDNS advertised)");
            *g = Some(ListenerHandle { task, _adv: adv, port });
        }
        Ok(())
    }

    fn maybe_close_listener(&self) {
        if self.pending.lock().unwrap().is_empty() {
            if let Some(h) = self.listener.lock().unwrap().take() {
                h.task.abort();
                tracing::info!("phone listener closed");
            }
        }
    }

    fn take_pending(&self, rid: &[u8]) -> Option<(UnlockRequest, oneshot::Sender<Resp>)> {
        let key: [u8; 16] = rid.try_into().ok()?;
        let mut p = self.pending.lock().unwrap();
        let e = p.get_mut(&key)?;
        let tx = e.tx.take()?;
        Some((e.req.clone(), tx))
    }

    fn pending_list(&self) -> Vec<PendingRequest> {
        let name = self.desktop_name();
        let now = Instant::now();
        self.pending
            .lock()
            .unwrap()
            .values()
            .filter(|e| e.tx.is_some() && e.req.expires_at > now)
            .map(|e| PendingRequest {
                rid: e.req.rid.to_vec(),
                kind: "unlock".into(),
                desktop: name.clone(),
                browser: e.req.browser.clone(),
                account: e.req.account.clone(),
                ttl_ms: e.req.expires_at.saturating_duration_since(now).as_millis().min(u32::MAX as u128) as u32,
                slot_id: e.slot_id.clone(),
                e_pub: e.e_pub.clone(),
            })
            .collect()
    }

    async fn approve_inner(self: &Arc<Self>, req: &UnlockRequest, slot: &Slot, cancel: CancellationToken) -> Result<Approval, ApproveError> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(req.rid, PendingEntry { req: req.clone(), slot_id: slot.slot_id.clone(), e_pub: slot.e_pub.clone(), tx: Some(tx) });
        let _pending = PendingGuard(self, req.rid);
        self.bump();
        self.ensure_listener().await.map_err(ApproveError::Other)?;
        self.notifier.notify("Unseal", "Open Unseal on your phone to unlock Bitwarden");
        let remaining = req.expires_at.saturating_duration_since(Instant::now());
        let out = tokio::select! {
            r = rx => match r { Ok(Resp::Share { share, result_tx }) => Ok((share, result_tx)), Ok(Resp::Deny) => Err(ApproveError::Denied), Err(_) => Err(ApproveError::Cancelled) },
            _ = cancel.cancelled() => Err(ApproveError::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(ApproveError::Expired),
        };
        let (share, result_tx) = out?;
        Ok(Approval {
            secret: Zeroizing::new(share),
            report: Box::new(move |st| {
                let _ = result_tx.send(st);
            }),
        })
    }

    async fn session(self: Arc<Self>, stream: TcpStream) -> Result<(), String> {
        let mut owner = self.storage.owner_changes(); // before reading, so no change is missed
        let Some(pairing) = self.storage.load_pairing().map_err(|e| e.to_string())? else {
            reject(stream, "unknown_phone").await;
            return Err("not paired".into());
        };
        let ident = self.storage.identity("Mac").map_err(|e| e.to_string())?;
        let (rd, mut wr) = net::split(stream);
        let mut rx = net::spawn_reader(rd);
        let noise = NoiseSession::new_responder(NoiseMode::Session, ident.d_static_priv.to_vec(), pairing.psk_lt.to_vec()).map_err(|e| e.to_string())?;
        let m1 = tokio::time::timeout(HANDSHAKE_TIMEOUT, rx.recv()).await.map_err(|_| "handshake timeout")?.ok_or("closed")?;
        noise.read_handshake(m1).map_err(|e| e.to_string())?;
        if noise.remote_static_public().as_deref() != Some(pairing.p_static_pub.as_slice()) {
            if let Ok(f) = unseal_proto::encode_prehandshake_error("unknown_phone".into()) {
                use tokio::io::AsyncWriteExt;
                let _ = wr.write_all(&f).await;
            }
            return Err("unknown phone static key".into());
        }
        net::write_frame(&mut wr, noise.write_handshake().map_err(|e| e.to_string())?).await.map_err(|e| e.to_string())?;

        let mut ver = self.version.subscribe();
        let (res_tx, mut res_rx) = mpsc::unbounded_channel::<(Vec<u8>, ResultStatus)>();
        let mut hello_done = false;
        let send = |noise: &NoiseSession, m: Message| noise.seal_message(m).map_err(|e| e.to_string());
        loop {
            // the phone may have been unpaired or replaced while this connection was open
            if !self.storage.is_paired(&pairing) {
                return Err("the phone is no longer paired".into());
            }
            tokio::select! {
                biased;
                Ok(()) = owner.changed() => {}
                frame = tokio::time::timeout(IDLE_TIMEOUT, rx.recv()) => {
                    let frame = match frame { Err(_) => return Err("idle timeout".into()), Ok(None) => return Ok(()), Ok(Some(f)) => f };
                    if !self.storage.is_paired(&pairing) {
                        return Err("the phone is no longer paired".into());
                    }
                    let msg = match noise.open_message(frame) {
                        Ok(m) => m,
                        Err(e) => { let _ = net::write_frame(&mut wr, send(&noise, Message::Error { code: "bad_message".into() })?).await; return Err(e.to_string()); }
                    };
                    match msg {
                        Message::Hello { proto, .. } => {
                            if proto != unseal_proto::PROTO_VERSION { net::write_frame(&mut wr, send(&noise, Message::Error { code: "unsupported_proto".into() })?).await.ok(); return Err("proto".into()); }
                            hello_done = true;
                            net::write_frame(&mut wr, send(&noise, Message::HelloAck { proto: 1, app: self.app_version.clone(), name: ident.name.clone() })?).await.map_err(|e| e.to_string())?;
                        }
                        Message::GetPending if hello_done => {
                            let reqs = self.pending_list();
                            net::write_frame(&mut wr, send(&noise, Message::Pending { reqs })?).await.map_err(|e| e.to_string())?;
                        }
                        Message::Approve { rid, share } if hello_done => {
                            let status = match self.take_pending(&rid) {
                                Some((req, tx)) if req.expires_at > Instant::now() => {
                                    let (result_tx, result_rx) = oneshot::channel();
                                    if tx.send(Resp::Share { share, result_tx }).is_ok() {
                                        let res_tx = res_tx.clone();
                                        let rid = rid.clone();
                                        tokio::spawn(async move { let st = result_rx.await.unwrap_or(ResultStatus::Cancelled); let _ = res_tx.send((rid, st)); });
                                        None
                                    } else { Some(ResultStatus::Cancelled) }
                                }
                                Some(_) => Some(ResultStatus::Expired),
                                None => Some(ResultStatus::Unknown),
                            };
                            if let Some(st) = status {
                                net::write_frame(&mut wr, send(&noise, Message::Result { rid, status: st.as_str().into() })?).await.map_err(|e| e.to_string())?;
                            }
                        }
                        Message::Deny { rid } if hello_done => {
                            if let Some((_, tx)) = self.take_pending(&rid) { let _ = tx.send(Resp::Deny); }
                        }
                        Message::Unpair if hello_done => {
                            tracing::info!("phone requested unpair");
                            if self.storage.clear_pairing_of(&pairing).map_err(|e| e.to_string())? {
                                // withdraws whatever is still being asked
                                self.pending.lock().unwrap().clear();
                            }
                            return Ok(());
                        }
                        _ => { net::write_frame(&mut wr, send(&noise, Message::Error { code: "unexpected".into() })?).await.ok(); return Err("unexpected message".into()); }
                    }
                }
                Some((rid, st)) = res_rx.recv() => {
                    net::write_frame(&mut wr, send(&noise, Message::Result { rid, status: st.as_str().into() })?).await.map_err(|e| e.to_string())?;
                    // phone closes the session after the result
                }
                Ok(()) = ver.changed() => {
                    if hello_done {
                        let reqs = self.pending_list();
                        net::write_frame(&mut wr, send(&noise, Message::Pending { reqs })?).await.map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
}

/// `Approver` for the paired phone.
pub struct PhoneApprover {
    svc: Arc<PhoneService>,
}

impl PhoneApprover {
    pub fn new(svc: Arc<PhoneService>) -> Self {
        Self { svc }
    }
}

#[async_trait::async_trait]
impl Approver for PhoneApprover {
    fn kind(&self) -> ApproverKind {
        ApproverKind::Phone
    }
    fn availability(&self) -> Availability {
        // A paired phone counts as Ready: reachability cannot be checked within 500 ms.
        match self.svc.storage.load_pairing() {
            Ok(Some(_)) => Availability::Ready,
            Ok(None) => Availability::NotSetUp("no phone paired".into()),
            Err(e) => Availability::Unavailable(e.to_string()),
        }
    }
    async fn approve(&self, req: &UnlockRequest, slot: &Slot, cancel: CancellationToken) -> Result<Approval, ApproveError> {
        self.svc.approve_inner(req, slot, cancel).await
    }
}

/// One unencrypted error frame instead of the handshake reply, then close.
async fn reject(mut s: TcpStream, code: &str) {
    use tokio::io::AsyncWriteExt;
    if let Ok(f) = unseal_proto::encode_prehandshake_error(code.into()) {
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            let _ = s.write_all(&f).await;
            let _ = s.shutdown().await;
        })
        .await;
    }
}
