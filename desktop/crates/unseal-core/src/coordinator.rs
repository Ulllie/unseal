use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::{sync::broadcast, task::JoinSet};
use tokio_util::sync::CancellationToken;
use unseal_crypto::{Header, Recipient, Slot, VaultBlob};
use unseal_platform::OwnerCheck;
use zeroize::Zeroizing;

use crate::{
    approver::{Approval, ApproveError, Approver, ApproverKind, Availability, ResultStatus, UnlockRequest},
    now_unix,
    storage::{PhonePairing, Storage},
};

/// TTL of an unlock request: the extension aborts at 60 s.
pub const REQUEST_TTL: Duration = Duration::from_secs(50);
pub const MAX_REQUESTS_PER_MINUTE: usize = 6;
/// After a request that was not approved, other programs have to wait before they may ask.
pub const PAUSE_AFTER_REFUSAL: Duration = Duration::from_secs(3);
/// `conn` of requests made by Unseal itself (change of the way to unlock).
const LOCAL: i32 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Available,
    HardwareUnavailable,
    NotEnabled,
}

#[derive(Debug, Clone)]
pub enum UnlockEvent {
    Waiting { user_id: String, browser: String, by: ApproverKind, expires_in: Duration },
    Finished { user_id: String, ok: bool },
    Enrolled { user_id: String },
    /// An account without a slot was unlocked in the browser: ask the user before saving anything.
    KeyOffered { user_id: String, browser: String },
    /// The saved key was made for fingerprints that are no longer the ones on this computer.
    FingerprintsChanged { user_id: String },
}

/// An account waiting for the user's consent. Holds only the already wrapped (encrypted) blob, in
/// memory: opening it needs the phone or Touch ID, so the open key never waits for the user's answer.
struct Offer {
    user_id: String,
    browser: String,
    reason: OfferReason,
    key_holder: KeyHolder,
    blob: VaultBlob,
}

/// Why the user is asked about an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfferReason {
    /// Not connected yet.
    New,
    /// Connected, and the same way to unlock stays; but the account has another encryption key now.
    KeyChanged,
    /// Connected for Touch ID, but with other fingerprints than the present ones.
    FingerprintsChanged,
    /// Connected for another way to unlock (its name).
    OtherOwner(String),
}

/// What the user is asked about a waiting account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOffer {
    pub user_id: String,
    pub browser: String,
    pub reason: OfferReason,
}

/// The way to unlock the user wants to change to.
#[derive(Clone)]
pub enum NewOwner {
    TouchId,
    /// The phone that is already paired.
    PairedPhone,
    /// A phone that has just proved itself by the code comparison; not saved yet.
    Phone(PhonePairing),
}

/// Who can open a newly wrapped key: the chosen method and its exact key.
#[derive(Clone, PartialEq)]
enum KeyHolder {
    Phone { phone_id: Vec<u8>, p_unlock_pub: Vec<u8>, paired_at: u64 },
    TouchId { m_bio_pub: Vec<u8> },
}

impl KeyHolder {
    fn of_phone(p: &PhonePairing) -> Self {
        KeyHolder::Phone { phone_id: p.phone_id.clone(), p_unlock_pub: p.p_unlock_pub.clone(), paired_at: p.paired_at }
    }
    fn holds(&self, s: &Slot) -> bool {
        match (self, &s.recipient) {
            (KeyHolder::Phone { phone_id, p_unlock_pub, .. }, Recipient::Phone { phone_id: id, p_unlock_pub: p, .. }) => phone_id == id && p_unlock_pub == p,
            (KeyHolder::TouchId { m_bio_pub }, Recipient::LocalBio { m_bio_pub: p }) => m_bio_pub == p,
            _ => false,
        }
    }
}

struct Active {
    rid: [u8; 16],
    conn: i32,
    token: CancellationToken,
}

#[derive(Default)]
struct State {
    offer: Option<Offer>,
    /// "Not now": do not ask again about these accounts until `reset_offers` or a restart.
    declined: HashSet<String>,
    /// The one request on the user's screen.
    active: Option<Active>,
    /// Until then only this connection may ask.
    pause: Option<(i32, Instant)>,
    recent: VecDeque<Instant>,
    last_unlock: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enrollment {
    /// Waiting for the user's consent (`accept_offer` / `decline_offer`); nothing is on disk yet.
    Offered,
    /// Already connected with this very key / declined / no unlock method ready: the key was dropped (zeroized) immediately.
    Dropped,
}

pub struct UnlockCoordinator {
    pub storage: Arc<Storage>,
    approvers: Vec<Arc<dyn Approver>>,
    state: Mutex<State>,
    events: broadcast::Sender<UnlockEvent>,
    ttl: Duration,
    owner_check: Arc<dyn OwnerCheck>,
    /// One change of the way to unlock at a time.
    changing: tokio::sync::Mutex<()>,
}

/// Ends a request however its future ends, including when it is dropped.
struct Running<'a> {
    c: &'a UnlockCoordinator,
    rid: [u8; 16],
    conn: i32,
    user_id: String,
    token: CancellationToken,
    ok: bool,
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.token.cancel();
        {
            let mut st = self.c.state.lock().unwrap();
            if st.active.as_ref().is_some_and(|a| a.rid == self.rid) {
                st.active = None;
            }
            if self.ok {
                st.last_unlock = Some(now_unix());
            } else if self.conn != LOCAL {
                st.pause = Some((self.conn, Instant::now() + PAUSE_AFTER_REFUSAL));
            }
        }
        let _ = self.c.events.send(UnlockEvent::Finished { user_id: self.user_id.clone(), ok: self.ok });
    }
}

impl UnlockCoordinator {
    pub fn new(storage: Arc<Storage>, approvers: Vec<Arc<dyn Approver>>, owner_check: Arc<dyn OwnerCheck>) -> Self {
        let (events, _) = broadcast::channel(32);
        Self { storage, approvers, state: Mutex::new(State::default()), events, ttl: REQUEST_TTL, owner_check, changing: tokio::sync::Mutex::new(()) }
    }

    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    pub fn events(&self) -> broadcast::Receiver<UnlockEvent> {
        self.events.subscribe()
    }

    pub fn last_unlock(&self) -> Option<u64> {
        self.state.lock().unwrap().last_unlock
    }

    pub fn approver_availability(&self) -> Vec<(crate::ApproverKind, Availability)> {
        self.approvers.iter().map(|a| (a.kind(), a.availability())).collect()
    }

    /// Local decision for `GetBiometricsStatus`. No IO beyond one small file read.
    pub fn status(&self, user_id: &str) -> StatusKind {
        if self.approvers.is_empty() || self.approvers.iter().all(|a| matches!(a.availability(), Availability::Unsupported(_) | Availability::NotSetUp(_))) {
            return StatusKind::HardwareUnavailable;
        }
        let blob = match self.storage.vault_load(user_id) {
            Ok(Some(b)) => b,
            _ => return StatusKind::NotEnabled,
        };
        let ready = self.approvers.iter().any(|a| a.availability() == Availability::Ready && blob.slots.iter().any(|s| s.kind == a.kind().slot_kind()));
        if ready {
            StatusKind::Available
        } else {
            StatusKind::HardwareUnavailable
        }
    }

    // ---- enrollment (passive shared-unlock sync) ----

    /// An open `user_key` arrived (passive Sync). Nothing is saved without a question: an account that is not
    /// connected, or whose key or owner differs from the saved one, is offered to the user; everything
    /// else is dropped (and zeroized) right here.
    pub fn offer_key(&self, user_id: &str, key: Zeroizing<String>, browser: &str) -> Enrollment {
        self.propose(user_id, &key, browser).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "enrollment failed");
            Enrollment::Dropped
        })
    }

    /// Save a key without a question. Dev builds only (`ctl import`).
    pub fn import_key(&self, user_id: &str, key: Zeroizing<String>) -> Result<(), String> {
        let holder = self.key_holder()?.ok_or("no unlock method is ready")?;
        self.storage.vault_save(&self.wrap_for(&holder, user_id, &key)?).map_err(|e| e.to_string())?;
        let _ = self.events.send(UnlockEvent::Enrolled { user_id: user_id.to_string() });
        Ok(())
    }

    /// The extension repeats Sync every few seconds, so the common "nothing to do" paths come first.
    fn propose(&self, user_id: &str, key: &str, browser: &str) -> Result<Enrollment, String> {
        let skip = |st: &State| st.offer.is_some() || st.declined.contains(user_id);
        if skip(&self.state.lock().unwrap()) {
            return Ok(Enrollment::Dropped);
        }
        let Some(key_holder) = self.key_holder()? else { return Ok(Enrollment::Dropped) };
        let reason = match self.storage.vault_load(user_id).map_err(|e| e.to_string())?.filter(|b| !b.slots.is_empty()) {
            None => OfferReason::New,
            Some(b) if b.slots.iter().any(|s| key_holder.holds(s)) => match &b.key_tag {
                Some(tag) if *tag != unseal_crypto::key_tag(&b.header, key.as_bytes()) => OfferReason::KeyChanged,
                // files of older versions have no tag until the next unlock
                _ => return Ok(Enrollment::Dropped),
            },
            Some(b) => match (&key_holder, &b.slots[0].recipient) {
                (KeyHolder::TouchId { .. }, Recipient::LocalBio { .. }) => OfferReason::FingerprintsChanged,
                _ => OfferReason::OtherOwner(slot_owner(&b.slots[0])),
            },
        };
        let blob = self.wrap_for(&key_holder, user_id, key)?;
        {
            let mut st = self.state.lock().unwrap();
            if skip(&st) {
                return Ok(Enrollment::Dropped);
            }
            st.offer = Some(Offer { user_id: user_id.to_string(), browser: browser.to_string(), reason, key_holder, blob });
        }
        let _ = self.events.send(UnlockEvent::KeyOffered { user_id: user_id.to_string(), browser: browser.to_string() });
        Ok(Enrollment::Offered)
    }

    /// The account waiting for consent.
    pub fn pending_offer(&self) -> Option<PendingOffer> {
        self.state.lock().unwrap().offer.as_ref().map(|o| PendingOffer { user_id: o.user_id.clone(), browser: o.browser.clone(), reason: o.reason.clone() })
    }

    /// The user agreed: save the offered account. `user_id` is the account the user was shown.
    /// If that takes the key away from another way to unlock, the owner of this Mac has to confirm it.
    pub async fn accept_offer(&self, user_id: &str) -> Result<(), String> {
        let offer = {
            let mut st = self.state.lock().unwrap();
            match &st.offer {
                Some(o) if o.user_id == user_id => st.offer.take().unwrap(),
                _ => return Err("this account is no longer waiting".into()),
            }
        };
        match &offer.reason {
            OfferReason::New | OfferReason::KeyChanged => {}
            OfferReason::FingerprintsChanged => self.confirm_owner("let the present fingerprints unlock Bitwarden".into()).await?,
            OfferReason::OtherOwner(old) => self.confirm_owner(format!("let {} unlock Bitwarden instead of {old}", self.holder_name(&offer.key_holder))).await?,
        }
        if self.key_holder()?.is_none_or(|h| h != offer.key_holder) {
            return Err("the way to unlock has changed".into());
        }
        self.storage.vault_save(&offer.blob).map_err(|e| e.to_string())?;
        let _ = self.events.send(UnlockEvent::Enrolled { user_id: offer.user_id });
        Ok(())
    }

    pub fn decline_offer(&self, user_id: &str) {
        let mut st = self.state.lock().unwrap();
        if st.offer.as_ref().is_some_and(|o| o.user_id == user_id) {
            st.offer = None;
            st.declined.insert(user_id.to_string());
        }
    }

    /// Forget the waiting account and earlier "Not now" answers (phone changed, or the user asked).
    pub fn reset_offers(&self) {
        let mut st = self.state.lock().unwrap();
        st.offer = None;
        st.declined.clear();
    }

    /// The key of the chosen method. `None`: nothing chosen, or it cannot be used right now.
    fn key_holder(&self) -> Result<Option<KeyHolder>, String> {
        Ok(match self.storage.method() {
            Some(ApproverKind::Phone) => {
                let p = self.storage.load_pairing().map_err(|e| e.to_string())?;
                p.map(|p| KeyHolder::Phone { phone_id: p.phone_id, p_unlock_pub: p.p_unlock_pub, paired_at: p.paired_at })
            }
            Some(ApproverKind::LocalBiometric) => self.storage.bio_ensure().map_err(|e| e.to_string())?.map(|m_bio_pub| KeyHolder::TouchId { m_bio_pub }),
            None => None,
        })
    }

    /// Wrap `key` for `holder` without saving it. Only `holder` can open the result.
    fn wrap_for(&self, holder: &KeyHolder, user_id: &str, key: &str) -> Result<VaultBlob, String> {
        let ident = self.storage.identity("").map_err(|e| e.to_string())?;
        let mut blob = self.storage.vault_load(user_id).ok().flatten().unwrap_or(VaultBlob {
            header: Header { bw_user_id: user_id.to_string(), desktop_id: ident.desktop_id.clone(), created_at: now_unix() },
            slots: vec![],
            key_tag: None,
        });
        let slot = match holder {
            KeyHolder::Phone { phone_id, p_unlock_pub, .. } => {
                let (_h, m_pub) = self.storage.m_se().map_err(|e| e.to_string())?;
                unseal_crypto::wrap_phone_slot(&blob.header, phone_id, p_unlock_pub, &m_pub, key.as_bytes())
            }
            KeyHolder::TouchId { m_bio_pub } => unseal_crypto::wrap_bio_slot(&blob.header, m_bio_pub, key.as_bytes()),
        }
        .map_err(|e| e.to_string())?;
        blob.remove_kind(unseal_crypto::KIND_PHONE);
        blob.remove_kind(unseal_crypto::KIND_LOCAL_BIO);
        blob.slots.push(slot);
        blob.key_tag = Some(unseal_crypto::key_tag(&blob.header, key.as_bytes()));
        Ok(blob)
    }

    // ---- changing the way to unlock ----

    fn holder_name(&self, h: &KeyHolder) -> String {
        match h {
            KeyHolder::TouchId { .. } => "Touch ID".into(),
            KeyHolder::Phone { .. } => self.storage.load_pairing().ok().flatten().map(|p| phone_label(&p.name)).unwrap_or_else(|| "the phone".into()),
        }
    }

    async fn confirm_owner(&self, reason: String) -> Result<(), String> {
        let check = self.owner_check.clone();
        tokio::task::spawn_blocking(move || check.confirm(&reason)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
    }

    fn connected_blobs(&self) -> Result<Vec<VaultBlob>, String> {
        let mut out = vec![];
        for user in self.storage.vault_list() {
            out.extend(self.storage.vault_load(&user).map_err(|e| e.to_string())?.filter(|b| !b.slots.is_empty()));
        }
        Ok(out)
    }

    fn holder_of(&self, new: &NewOwner) -> Result<KeyHolder, String> {
        Ok(match new {
            NewOwner::TouchId => KeyHolder::TouchId { m_bio_pub: self.storage.bio_ensure().map_err(|e| e.to_string())?.ok_or("Touch ID is not available right now")? },
            NewOwner::PairedPhone => KeyHolder::of_phone(&self.storage.load_pairing().map_err(|e| e.to_string())?.ok_or("no phone paired")?),
            NewOwner::Phone(p) => KeyHolder::of_phone(p),
        })
    }

    /// Keys that someone other than `holder` can open now.
    fn held_by_others(&self, holder: &KeyHolder) -> Result<Vec<VaultBlob>, String> {
        Ok(self.connected_blobs()?.into_iter().filter(|b| !b.slots.iter().any(|s| holder.holds(s))).collect())
    }

    /// Will `change_owner` ask the present way to unlock (`true`) or the owner of this Mac (`false`)?
    pub fn asks_present_holder(&self, new: &NewOwner) -> bool {
        self.holder_of(new).and_then(|h| self.held_by_others(&h)).is_ok_and(|b| !b.is_empty())
    }

    /// Change the way to unlock. Every connected key is opened by its present holder, who is told the new
    /// one by name, and is handed over at once. Without keys to hand over, the owner of this Mac confirms
    /// (Touch ID or login password). Nothing changes unless all of it succeeds.
    pub async fn change_owner(&self, new: NewOwner) -> Result<(), String> {
        let _one = self.changing.try_lock().map_err(|_| "another change is still open")?;
        let holder = self.holder_of(&new)?;
        let name = match &new {
            NewOwner::Phone(p) => phone_label(&p.name),
            _ => self.holder_name(&holder),
        };
        let moving = self.held_by_others(&holder)?;
        if moving.iter().any(|b| self.fingerprints_changed(b)) {
            return Err("the fingerprints on this Mac have changed, so Touch ID cannot approve this. Unlock Bitwarden with your master password and answer the question of Unseal, or choose \u{201c}Turn off...\u{201d} in the Unseal menu and set Unseal up again".into());
        }
        if moving.is_empty() {
            self.confirm_owner(format!("let {name} unlock Bitwarden")).await?;
        }
        let mut moved = vec![];
        for blob in &moving {
            let user = &blob.header.bw_user_id;
            let key = self.request(LOCAL, blob, &format!("Unseal: change to {name}"), &short_account(user), Some(name.clone())).await;
            let key = key.ok_or("the change was not confirmed the way you unlock now, so nothing has changed. If you can no longer use it, choose \u{201c}Turn off...\u{201d} in the Unseal menu and set Unseal up again")?;
            moved.push(self.wrap_for(&holder, user, &key)?);
        }
        // turned off, unpaired or connected anew while the question was open
        if moving.iter().any(|b| !self.storage.vault_load(&b.header.bw_user_id).ok().flatten().is_some_and(|now| now.slots[0].slot_id == b.slots[0].slot_id)) {
            return Err("the connected accounts have changed meanwhile".into());
        }
        self.cancel_requests();
        match &new {
            NewOwner::TouchId => self.storage.set_method(Some(ApproverKind::LocalBiometric)),
            NewOwner::PairedPhone => {
                if !self.storage.load_pairing().ok().flatten().is_some_and(|p| KeyHolder::of_phone(&p) == holder) {
                    return Err("the phone has been disconnected meanwhile".into());
                }
                self.storage.set_method(Some(ApproverKind::Phone))
            }
            NewOwner::Phone(p) => self.storage.save_pairing(p),
        }
        .map_err(|e| e.to_string())?;
        for b in &moved {
            self.storage.vault_save(b).map_err(|e| e.to_string())?;
        }
        self.reset_offers();
        Ok(())
    }

    // ---- unlock ----

    /// Run an unlock for `user_id`, asked for by the connection `conn`. Returns the open key (opaque base64
    /// string) or `None`. Always returns by `ttl` (50 s).
    pub async fn unlock(&self, conn: i32, user_id: &str, browser: &str, account: &str) -> Option<Zeroizing<String>> {
        let blob = self.storage.vault_load(user_id).ok().flatten()?;
        if self.fingerprints_changed(&blob) {
            let _ = self.events.send(UnlockEvent::FingerprintsChanged { user_id: user_id.to_string() });
            return None;
        }
        self.request(conn, &blob, browser, account, None).await
    }

    fn fingerprints_changed(&self, blob: &VaultBlob) -> bool {
        blob.slots.iter().any(|s| matches!(&s.recipient, Recipient::LocalBio { m_bio_pub } if self.storage.bio_key_lost(m_bio_pub)))
    }

    /// Take the question of this connection off the screen (its browser has gone).
    pub fn cancel_conn(&self, conn: i32) {
        if let Some(a) = self.state.lock().unwrap().active.as_ref().filter(|a| a.conn == conn) {
            a.token.cancel();
        }
    }

    pub fn cancel_requests(&self) {
        if let Some(a) = &self.state.lock().unwrap().active {
            a.token.cancel();
        }
    }

    /// Only one question is open at a time, so what the user sees is what gets approved: a new request
    /// replaces one of the same connection, never one of another program.
    fn admit(&self, conn: i32) -> Option<([u8; 16], CancellationToken)> {
        let mut st = self.state.lock().unwrap();
        let now = Instant::now();
        if conn != LOCAL {
            if st.active.as_ref().is_some_and(|a| a.conn != conn) {
                tracing::warn!(conn, "refused: another program is already asking");
                return None;
            }
            if st.pause.is_some_and(|(c, until)| c != conn && until > now) {
                tracing::warn!(conn, "refused: asked right after another request was not approved");
                return None;
            }
            while st.recent.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
                st.recent.pop_front();
            }
            if st.recent.len() >= MAX_REQUESTS_PER_MINUTE {
                tracing::warn!("rate limit: too many unlock requests");
                return None;
            }
            st.recent.push_back(now);
        }
        if let Some(old) = st.active.take() {
            old.token.cancel();
        }
        let mut rid = [0u8; 16];
        getrandom::getrandom(&mut rid).unwrap();
        let token = CancellationToken::new();
        st.active = Some(Active { rid, conn, token: token.clone() });
        Some((rid, token))
    }

    async fn request(&self, conn: i32, blob: &VaultBlob, browser: &str, account: &str, change_to: Option<String>) -> Option<Zeroizing<String>> {
        let (rid, token) = self.admit(conn)?;
        let user_id = blob.header.bw_user_id.clone();
        let mut running = Running { c: self, rid, conn, user_id: user_id.clone(), token: token.clone(), ok: false };
        let req = UnlockRequest { rid, user_id: user_id.clone(), browser: browser.into(), account: account.into(), change_to, expires_at: Instant::now() + self.ttl };
        let by = if blob.slots.iter().any(|s| s.kind == unseal_crypto::KIND_PHONE) { ApproverKind::Phone } else { ApproverKind::LocalBiometric };
        let _ = self.events.send(UnlockEvent::Waiting { user_id, browser: browser.into(), by, expires_in: self.ttl });
        let key = self.run(&req, blob, token).await;
        running.ok = key.is_some();
        key
    }

    async fn run(&self, req: &UnlockRequest, blob: &VaultBlob, token: CancellationToken) -> Option<Zeroizing<String>> {
        let mut set: JoinSet<(usize, Result<Approval, ApproveError>)> = JoinSet::new();
        let child = token.child_token();
        for (i, a) in self.approvers.iter().enumerate() {
            let Some(slot) = blob.slots.iter().find(|s| s.kind == a.kind().slot_kind()) else { continue };
            if a.availability() != Availability::Ready {
                continue;
            }
            let (a, slot, req, c) = (a.clone(), slot.clone(), req.clone(), child.clone());
            set.spawn(async move { (i, a.approve(&req, &slot, c).await) });
        }
        if set.is_empty() {
            return None;
        }
        let remaining = req.expires_at.saturating_duration_since(Instant::now());
        let outcome = tokio::time::timeout(remaining, async {
            while let Some(joined) = set.join_next().await {
                if let Ok((i, Ok(approval))) = joined {
                    return Some((i, approval));
                }
                // denied / failed: wait for the others
            }
            None
        })
        .await;
        child.cancel();
        set.abort_all();
        if token.is_cancelled() {
            return None; // withdrawn at the very moment it was approved
        }
        let (idx, approval) = match outcome {
            Ok(Some(x)) => x,
            _ => return None,
        };
        let kind = self.approvers[idx].kind();
        let slot = blob.slots.iter().find(|s| s.kind == kind.slot_kind())?.clone();
        let opened = self.open_slot(blob, &slot, &approval);
        match opened {
            Ok(key) => {
                // re-wrap with a fresh ephemeral key: an intercepted share becomes useless.
                // Always for the same holder; `change_owner` moves the key itself.
                if req.change_to.is_none() {
                    if let Err(e) = self.rewrap(blob, &slot, &key) {
                        tracing::warn!(error = %e, "re-wrap after unlock failed (old slot kept)");
                    }
                }
                (approval.report)(ResultStatus::Ok);
                Some(key)
            }
            Err(e) => {
                tracing::warn!(error = %e, "slot open failed");
                (approval.report)(ResultStatus::DecryptFailed);
                None
            }
        }
    }

    fn open_slot(&self, blob: &VaultBlob, slot: &unseal_crypto::Slot, approval: &Approval) -> Result<Zeroizing<String>, String> {
        let mut pt = if slot.kind == unseal_crypto::KIND_LOCAL_BIO {
            unseal_crypto::unwrap_bio_slot(&blob.header, slot, &approval.secret)
        } else {
            let (handle, _) = self.storage.m_se().map_err(|e| e.to_string())?;
            let z_m = self.storage.hw.ecdh(&handle, &slot.e_pub).map_err(|e| e.to_string())?;
            unseal_crypto::unwrap_phone_slot(&blob.header, slot, &approval.secret, &z_m)
        }
        .map_err(|e| e.to_string())?;
        let s = String::from_utf8(std::mem::take(&mut *pt)).map_err(|_| "user key is not utf-8".to_string())?;
        Ok(Zeroizing::new(s))
    }

    fn rewrap(&self, blob: &VaultBlob, old: &unseal_crypto::Slot, key: &str) -> Result<(), String> {
        // the account may have been disconnected (unpaired) while the request was open
        let on_disk = self.storage.vault_load(&blob.header.bw_user_id).map_err(|e| e.to_string())?;
        if !on_disk.is_some_and(|b| b.slots.iter().any(|s| s.slot_id == old.slot_id)) {
            return Err("the account has changed meanwhile".into());
        }
        let new = match &old.recipient {
            Recipient::Phone { phone_id, p_unlock_pub, m_se_pub } => unseal_crypto::wrap_phone_slot(&blob.header, phone_id, p_unlock_pub, m_se_pub, key.as_bytes()),
            Recipient::LocalBio { m_bio_pub } => unseal_crypto::wrap_bio_slot(&blob.header, m_bio_pub, key.as_bytes()),
            Recipient::Other(_) => return Err("unknown slot".into()),
        }
        .map_err(|e| e.to_string())?;
        let mut b = blob.clone();
        b.slots.retain(|s| s.slot_id != old.slot_id);
        b.slots.push(new);
        b.key_tag = Some(unseal_crypto::key_tag(&b.header, key.as_bytes()));
        self.storage.vault_save(&b).map_err(|e| e.to_string())
    }
}

/// "iPhone “Anna's iPhone”"; the name comes from the phone.
fn phone_label(name: &str) -> String {
    format!("iPhone \u{201c}{name}\u{201d}")
}

/// The protocol carries no email, only the account id.
pub fn short_account(user_id: &str) -> String {
    format!("account {}", user_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(8).collect::<String>())
}

fn slot_owner(s: &Slot) -> String {
    match &s.recipient {
        Recipient::LocalBio { .. } => "Touch ID".into(),
        Recipient::Phone { .. } => "another iPhone".into(),
        Recipient::Other(_) => "another way to unlock".into(),
    }
}
