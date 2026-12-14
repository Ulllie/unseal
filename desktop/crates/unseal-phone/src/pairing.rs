use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use unseal_core::{hex, now_unix, NewHolder, PhoneKind, PhonePairing, UnlockCoordinator};
use unseal_proto::{Message, NoiseMode, NoiseSession, QrPayload};
use zeroize::Zeroizing;

use crate::{
    net::{self, Channel, Reader, ACCEPT_RETRY, HANDSHAKE_TIMEOUT},
    service::{rand_hex8, PhoneService},
};

pub const QR_TTL_SECS: u64 = 120;

#[derive(Debug, Clone)]
pub enum PairingEvent {
    /// Both sides show this code; the user compares and confirms on both devices.
    SasReady { sas: String, phone_name: String },
    /// Both sides confirmed the code; now the change itself has to be approved.
    /// `phone`: with its kind, see `PhoneKind::label`. `on_mac`: by the owner of this Mac, otherwise by the present way to unlock.
    Approving { phone: String, on_mac: bool },
    Paired { phone_name: String },
    Failed(String),
    Expired,
}

/// Decides whether the phone that passed the code comparison may unlock from now on, and saves it.
#[async_trait::async_trait]
pub trait PairingGate: Send + Sync {
    async fn adopt(&self, phone: PhonePairing) -> Result<(), String>;
    /// See `PairingEvent::Approving::on_mac`.
    fn asks_on_mac(&self, _phone: &PhonePairing) -> bool {
        true
    }
}

#[async_trait::async_trait]
impl PairingGate for UnlockCoordinator {
    async fn adopt(&self, phone: PhonePairing) -> Result<(), String> {
        self.change_holder(NewHolder::Phone(phone)).await
    }
    fn asks_on_mac(&self, phone: &PhonePairing) -> bool {
        !self.asks_present_holder(&NewHolder::Phone(phone.clone()))
    }
}

/// The code on the screen and the one connection that waits for its confirmation.
type Waiting = Arc<Mutex<Option<(String, oneshot::Sender<()>)>>>;

#[derive(Clone)]
pub struct PairingControl {
    waiting: Waiting,
    cancel: CancellationToken,
}

impl PairingControl {
    /// User confirmed on the Mac that the phone shows `sas`. Counts only for the connection that showed
    /// this very code and is still open. `false`: there is none.
    pub fn confirm(&self, sas: &str) -> bool {
        let mut w = self.waiting.lock().unwrap();
        match w.take() {
            Some((shown, tx)) if shown == sas => tx.send(()).is_ok(),
            other => {
                *w = other;
                false
            }
        }
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

pub struct PairingSession {
    pub qr: String,
    pub expires_at_unix: u64,
    pub events: mpsc::Receiver<PairingEvent>,
    pub control: PairingControl,
}

fn clean_name(raw: &str, kind: PhoneKind) -> String {
    unseal_core::clean_text(raw, 40).unwrap_or_else(|| kind.noun().into())
}

impl PhoneService {
    pub async fn start_pairing(self: &Arc<Self>, gate: Arc<dyn PairingGate>) -> Result<PairingSession, String> {
        let ident = self.storage.identity("Mac").map_err(|e| e.to_string())?;
        let psk_qr = unseal_proto::random_bytes(32);
        let l = match TcpListener::bind("[::]:0").await {
            Ok(l) => l,
            Err(_) => TcpListener::bind("0.0.0.0:0").await.map_err(|e| e.to_string())?,
        };
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let exp = now_unix() + QR_TTL_SECS;
        let mut addrs = net::local_addrs();
        if self.allow_loopback {
            addrs.push("127.0.0.1".into());
        }
        let qr = unseal_proto::qr_encode(QrPayload { desktop_id: ident.desktop_id.clone(), d_static_pub: ident.d_static_pub.clone(), psk_qr: psk_qr.clone(), addrs, port, exp, name: ident.name.clone() }).map_err(|e| e.to_string())?;
        let adv = self.discovery.advertise(&rand_hex8(), port, &[("v", "1"), ("p", &unseal_proto::pair_disc_tag(psk_qr.clone()))]).map_err(|e| e.to_string())?;

        let (ev_tx, events) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        let control = PairingControl { waiting: Waiting::default(), cancel: cancel.clone() };
        let waiting = control.waiting.clone();
        let svc = self.clone();
        let psk = Zeroizing::new(psk_qr);
        let d_static = ident.d_static_priv.clone();
        tokio::spawn(async move {
            let _adv = adv; // unregister mDNS when the pairing window ends
            let deadline = tokio::time::Instant::now() + Duration::from_secs(QR_TTL_SECS);
            // handshakes run side by side: a silent connection does not keep the phone waiting
            let mut handshakes: JoinSet<Result<Channel, String>> = JoinSet::new();
            loop {
                let accepted = tokio::select! {
                    a = l.accept() => a,
                    Some(done) = handshakes.join_next() => {
                        let Ok(Ok(channel)) = done else { continue };
                        let mut shown = false;
                        let result = svc.pair_conn(channel, &ev_tx, &waiting, &cancel, deadline, &mut shown, &*gate).await;
                        waiting.lock().unwrap().take();
                        match result {
                            Ok(()) => return, // QR is one-shot
                            // The user has seen a code of this QR: it may be confirmed already, so nobody else may use it.
                            Err(e) if shown => {
                                tracing::warn!(error = %e, "pairing failed after the code was shown");
                                let _ = ev_tx.send(PairingEvent::Failed(format!("The connection to the phone was lost ({e}). Start again with a new code."))).await;
                                return;
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "pair connection failed");
                                continue;
                            }
                        }
                    }
                    _ = tokio::time::sleep_until(deadline) => { let _ = ev_tx.send(PairingEvent::Expired).await; return; }
                    _ = cancel.cancelled() => { let _ = ev_tx.send(PairingEvent::Failed("cancelled".into())).await; return; }
                };
                let Ok((s, peer)) = accepted else {
                    tokio::time::sleep(ACCEPT_RETRY).await;
                    continue;
                };
                if !net::peer_allowed(peer.ip(), svc.allow_loopback) {
                    continue;
                }
                let stranger = svc.strangers.admit(peer.ip());
                match NoiseSession::new_responder(NoiseMode::Pair, d_static.to_vec(), psk.to_vec()) {
                    Ok(noise) => drop(handshakes.spawn(net::handshake(s, stranger, noise, |_| Ok(())))),
                    Err(e) => tracing::error!(error = %e, "cannot answer a pairing connection"),
                }
            }
        });
        Ok(PairingSession { qr, expires_at_unix: exp, events, control })
    }

    /// `Ok`: the QR is used up (paired, or the user said no). `shown`: the user has seen the code.
    #[allow(clippy::too_many_arguments)]
    async fn pair_conn(
        self: &Arc<Self>,
        channel: Channel,
        ev: &mpsc::Sender<PairingEvent>,
        waiting: &Waiting,
        cancel: &CancellationToken,
        deadline: tokio::time::Instant,
        shown: &mut bool,
        gate: &dyn PairingGate,
    ) -> Result<(), String> {
        let ident = self.storage.identity("Mac").map_err(|e| e.to_string())?;
        let Channel { noise, mut rx, mut wr } = channel;
        let p_static = noise.remote_static_public().ok_or("no static key")?;
        let sas = noise.sas().map_err(|e| e.to_string())?;

        async fn recv(rx: &mut Reader, noise: &NoiseSession, until: tokio::time::Instant) -> Result<Message, String> {
            let f = tokio::time::timeout_at(until, rx.recv()).await.map_err(|_| "timeout")?.ok_or("closed")?;
            noise.open_message(f).map_err(|e| e.to_string())
        }
        let send = |m: Message| noise.seal_message(m).map_err(|e| e.to_string());

        // hello -> hello_ack -> pair_req, without the user and therefore at once
        let soon = tokio::time::Instant::now() + HANDSHAKE_TIMEOUT;
        let kind = match recv(&mut rx, &noise, soon).await? {
            Message::Hello { proto: 1, platform, .. } => PhoneKind::from_platform(&platform),
            _ => return Err("expected hello".into()),
        };
        net::write_frame(&mut wr, send(Message::HelloAck { proto: 1, app: self.app_version().into(), name: ident.name.clone() })?).await.map_err(|e| e.to_string())?;
        let (phone_id, phone_name, p_unlock) = match recv(&mut rx, &noise, soon).await? {
            Message::PairReq { phone_id, name, p_unlock } => (phone_id, clean_name(&name, kind), p_unlock),
            _ => return Err("expected pair_req".into()),
        };
        unseal_crypto::validate_pub(&p_unlock).map_err(|e| e.to_string())?;
        let (confirm, mut confirmed) = oneshot::channel();
        *waiting.lock().unwrap() = Some((sas.clone(), confirm));
        *shown = true;
        let _ = ev.send(PairingEvent::SasReady { sas, phone_name: phone_name.clone() }).await;

        let mut phone_ok = false;
        let mut mac_ok = false;
        loop {
            if phone_ok && mac_ok {
                break;
            }
            tokio::select! {
                m = recv(&mut rx, &noise, deadline) => match m? {
                    Message::PairConfirm => phone_ok = true,
                    Message::PairCancel => { let _ = ev.send(PairingEvent::Failed("cancelled on phone".into())).await; return Ok(()); }
                    _ => return Err("unexpected message".into()),
                },
                Ok(()) = &mut confirmed, if !mac_ok => mac_ok = true,
                _ = cancel.cancelled() => {
                    net::write_frame(&mut wr, send(Message::PairReject { reason: "user_rejected".into() })?).await.ok();
                    let _ = ev.send(PairingEvent::Failed("rejected on Mac".into())).await;
                    return Ok(());
                }
            }
        }

        let psk_lt = unseal_proto::random_bytes(32);
        let k_disc = unseal_proto::random_bytes(32);
        let pairing = PhonePairing { phone_id: phone_id.clone(), name: phone_name.clone(), kind, p_static_pub: p_static, p_unlock_pub: p_unlock, psk_lt: Zeroizing::new(psk_lt.clone()), k_disc: Zeroizing::new(k_disc.clone()), paired_at: now_unix() };
        let _ = ev.send(PairingEvent::Approving { phone: pairing.label(), on_mac: gate.asks_on_mac(&pairing) }).await;
        // The phone has nothing more to say: any message, or a closed connection, ends the attempt.
        let refused = tokio::select! {
            r = gate.adopt(pairing) => r.err(),
            _ = rx.recv() => return Err("the phone has left".into()),
            _ = cancel.cancelled() => Some("rejected on Mac".into()),
        };
        if let Some(e) = refused {
            net::write_frame(&mut wr, send(Message::PairReject { reason: "user_rejected".into() })?).await.ok();
            let _ = ev.send(PairingEvent::Failed(e)).await;
            return Ok(());
        }
        net::write_frame(&mut wr, send(Message::PairAccept { desktop_id: ident.desktop_id.clone(), name: ident.name.clone(), psk_lt, k_disc })?).await.map_err(|e| e.to_string())?;
        tracing::info!(phone = %phone_name, phone_id = %hex(&phone_id), "phone paired");
        let _ = ev.send(PairingEvent::Paired { phone_name }).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use unseal_core::PhoneKind;

    #[test]
    fn names_are_one_clean_line() {
        assert_eq!(super::clean_name("Anna\u{2019}s iPhone", PhoneKind::Iphone), "Anna\u{2019}s iPhone");
        assert_eq!(super::clean_name("a\n\u{202e}b\u{201d}", PhoneKind::Iphone), "ab");
        assert_eq!(super::clean_name(" \u{200b}\n", PhoneKind::Iphone), "iPhone");
        assert_eq!(super::clean_name("", PhoneKind::Android), "Android phone");
        assert_eq!(super::clean_name(&"x".repeat(500), PhoneKind::Iphone).len(), 40);
    }
}
