//! In-process end-to-end: pairing (QR+SAS) -> enrollment -> unlock via real TCP/Noise with phone-sim,
//! real Secure Enclave M_se, dev file key store.
use std::{net::SocketAddr, sync::Arc, time::Duration};

use phone_sim::SimPhone;
use unseal_core::{Approver, ApproverKind, BiometricApprover, Enrollment, NewOwner, OfferReason, StatusKind, Storage, UnlockCoordinator, UnlockEvent};
use unseal_phone::{PairingEvent, PhoneApprover, PhoneService};
use unseal_platform::{BiometricKey, BiometricState, Discovery, HardwareKey, Notifier, OwnerCheck, PlatformError, SecureKeyStore};
use unseal_platform_macos::{FileStore, KeychainFallbackKey, SecureEnclaveKey};
use zeroize::Zeroizing;

struct NoDisc;
impl Discovery for NoDisc {
    fn advertise(&self, _i: &str, _p: u16, _t: &[(&str, &str)]) -> Result<Box<dyn Send>, PlatformError> {
        Ok(Box::new(()))
    }
}
struct NoNotify;
impl Notifier for NoNotify {
    fn notify(&self, _t: &str, _b: &str) {}
}

/// Stand-in for the "Touch ID or password" dialog.
#[derive(Default)]
struct FakeOwner(std::sync::Mutex<(bool, Vec<String>)>);
impl FakeOwner {
    fn new(answer: bool) -> Arc<Self> {
        Arc::new(Self(std::sync::Mutex::new((answer, vec![]))))
    }
    fn set(&self, answer: bool) {
        self.0.lock().unwrap().0 = answer;
    }
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().1)
    }
}
impl OwnerCheck for FakeOwner {
    fn confirm(&self, reason: &str) -> Result<(), PlatformError> {
        let mut g = self.0.lock().unwrap();
        g.1.push(reason.into());
        g.0.then_some(()).ok_or(PlatformError::Unavailable("refused".into()))
    }
}

/// Pairs `phone`, with the user pressing "Codes match". Returns the events after that.
async fn pair(svc: &Arc<PhoneService>, coord: &Arc<UnlockCoordinator>, phone: &mut SimPhone) -> (Result<String, String>, Vec<PairingEvent>) {
    let mut ps = svc.start_pairing(coord.clone()).await.unwrap();
    let (qr, ctl) = (ps.qr.clone(), ps.control.clone());
    let events = tokio::spawn(async move {
        let mut out = vec![];
        while let Some(e) = ps.events.recv().await {
            if let PairingEvent::SasReady { sas, .. } = &e {
                assert!(!ctl.confirm("000 000 0"), "only the code on the screen counts");
                assert!(ctl.confirm(sas));
            }
            out.push(e);
        }
        out
    });
    let r = phone.pair(&qr, |_| true).await;
    (r, events.await.unwrap())
}

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+Pw==";

async fn setup() -> (Arc<Storage>, Arc<PhoneService>, Arc<UnlockCoordinator>, SimPhone, tempdir::D) {
    let dir = tempdir::D::new();
    let storage = Arc::new(Storage::open(dir.0.clone(), Arc::new(FileStore::new(dir.0.join("keys")).unwrap()), Arc::new(SecureEnclaveKey)).unwrap());
    storage.identity("Test Mac").unwrap();
    let svc = PhoneService::new(storage.clone(), Arc::new(NoDisc), Arc::new(NoNotify), true);
    let coord = Arc::new(UnlockCoordinator::new(storage.clone(), vec![Arc::new(PhoneApprover::new(svc.clone())) as Arc<dyn Approver>], FakeOwner::new(true)).with_ttl(Duration::from_secs(8)));
    let mut phone = SimPhone::new("Sim");
    let (phone_sas, events) = pair(&svc, &coord, &mut phone).await;
    let PairingEvent::SasReady { sas, .. } = &events[0] else { panic!("{events:?}") };
    assert_eq!(*sas, phone_sas.expect("pair"), "SAS equal on both sides");
    (storage, svc, coord, phone, dir)
}

mod tempdir {
    pub struct D(pub std::path::PathBuf);
    impl D {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!("unseal-test-{}", unseal_core::hex(&unseal_proto::random_bytes(6))));
            std::fs::create_dir_all(&p).unwrap();
            D(p)
        }
    }
    impl Drop for D {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn wait_port(svc: &PhoneService) -> SocketAddr {
    for _ in 0..100 {
        if let Some(p) = svc.session_port() {
            return SocketAddr::from(([127, 0, 0, 1], p));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("listener never opened")
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_enroll_unlock_deny_unpair() {
    let (storage, svc, coord, phone, _d) = setup().await;
    let desktop = unseal_core::hex(&storage.identity("x").unwrap().desktop_id);
    assert_eq!(coord.status("user-1"), StatusKind::NotEnabled);

    // a new account is only offered: nothing on disk until the user agrees, repeats stay silent
    let offer = |u: &str| coord.offer_key(u, KEY.to_string().into(), "TestBrowser");
    assert_eq!(offer("user-1"), Enrollment::Offered);
    assert_eq!(offer("user-1"), Enrollment::Dropped);
    assert_eq!(offer("user-2"), Enrollment::Dropped, "one question at a time");
    assert_eq!(coord.pending_offer().map(|o| (o.user_id, o.browser, o.reason)), Some(("user-1".into(), "TestBrowser".into(), OfferReason::New)));
    assert!(storage.vault_load("user-1").unwrap().is_none());
    assert!(coord.accept_offer("user-2").await.is_err(), "consent is bound to the account shown");

    // "Not now" is remembered for that account only, until reset
    coord.decline_offer("user-1");
    assert_eq!(offer("user-1"), Enrollment::Dropped);
    assert_eq!(offer("user-2"), Enrollment::Offered);
    coord.decline_offer("user-2");
    assert!(storage.vault_list().is_empty());

    // the menu item asks again, but saves nothing by itself
    coord.reset_offers();
    assert_eq!(offer("user-2"), Enrollment::Offered);
    assert!(storage.vault_list().is_empty());

    // consent saves the offered key; a connected account is never offered again
    coord.reset_offers();
    assert_eq!(offer("user-1"), Enrollment::Offered);
    coord.accept_offer("user-1").await.unwrap();
    assert_eq!(offer("user-1"), Enrollment::Dropped);
    assert_eq!(coord.status("user-1"), StatusKind::Available);
    let before = storage.vault_load("user-1").unwrap().unwrap();
    let raw = std::fs::read_dir(storage.dir.join("vault")).unwrap().next().unwrap().unwrap().path();
    assert!(!String::from_utf8_lossy(&std::fs::read(&raw).unwrap()).contains(KEY), "key never on disk in clear");

    // approve
    let c2 = coord.clone();
    let t = tokio::spawn(async move { c2.unlock(1, "user-1", "TestBrowser", "me@example.com").await });
    let addr = wait_port(&svc).await;
    let r = phone.unlock(&desktop, addr, true, Duration::from_secs(5)).await.unwrap();
    assert_eq!(r, vec!["ok"]);
    assert_eq!(t.await.unwrap().as_deref().map(|s| s.as_str()), Some(KEY));
    let after = storage.vault_load("user-1").unwrap().unwrap();
    assert_ne!(before.slots[0].e_pub, after.slots[0].e_pub, "slot re-wrapped after use");
    assert!(svc.session_port().is_none(), "listener closed when idle");

    // deny
    let c2 = coord.clone();
    let t = tokio::spawn(async move { c2.unlock(1, "user-1", "TestBrowser", "me@example.com").await });
    let addr = wait_port(&svc).await;
    assert_eq!(phone.unlock(&desktop, addr, false, Duration::from_secs(5)).await.unwrap(), vec!["denied"]);
    assert!(t.await.unwrap().is_none());

    // expiry without phone: returns None by TTL (8 s in this test)
    let t0 = std::time::Instant::now();
    assert!(coord.unlock(1, "user-1", "TestBrowser", "me@example.com").await.is_none());
    assert!(t0.elapsed() < Duration::from_secs(9));

    // unknown phone gets pre-handshake error
    let other = SimPhone::new("Other");
    let mut other = other;
    other.desktops = phone.desktops.clone();
    let c2 = coord.clone();
    let t = tokio::spawn(async move { c2.unlock(1, "user-1", "TestBrowser", "me@example.com").await });
    let addr = wait_port(&svc).await;
    let e = other.unlock(&desktop, addr, true, Duration::from_secs(2)).await.unwrap_err();
    assert!(e.contains("unknown_phone"), "{e}");
    t.abort();

    // an offer made for a phone that is gone cannot be accepted
    assert_eq!(offer("user-3"), Enrollment::Offered);
    storage.clear_pairing().unwrap();
    assert!(coord.accept_offer("user-3").await.is_err());
    assert!(storage.vault_list().is_empty());
    assert_eq!(offer("user-3"), Enrollment::Dropped, "no phone paired");
}

/// Software stand-in for the Touch ID sensor.
#[derive(Default)]
struct FakeTouch(std::sync::Mutex<Finger>);
#[derive(Default)]
struct Finger {
    state: Option<BiometricState>,
    set: u8,
    /// How the next prompts end: `Some(ok)`, or wait until cancelled.
    answer: Option<bool>,
    prompts: Vec<String>,
    cancelled: Vec<u64>,
}
impl BiometricKey for FakeTouch {
    fn state(&self) -> BiometricState {
        self.0.lock().unwrap().state.unwrap_or(BiometricState::Ready)
    }
    fn enrolled_set(&self) -> Option<Vec<u8>> {
        (self.state() == BiometricState::Ready).then(|| vec![self.0.lock().unwrap().set])
    }
    fn create(&self) -> Result<(Vec<u8>, Vec<u8>), PlatformError> {
        KeychainFallbackKey.create()
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        self.0.lock().unwrap().prompts.push(reason.into());
        loop {
            let f = self.0.lock().unwrap();
            if f.cancelled.contains(&prompt) || f.answer == Some(false) {
                return Err(PlatformError::Unavailable("cancelled".into()));
            }
            if f.answer == Some(true) {
                return KeychainFallbackKey.ecdh(handle, peer_pub);
            }
            drop(f);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn cancel(&self, prompt: u64) {
        self.0.lock().unwrap().cancelled.push(prompt);
    }
}

fn touch_setup() -> (Arc<Storage>, Arc<FakeTouch>, Arc<UnlockCoordinator>, Arc<PhoneService>, tempdir::D) {
    let (s, t, c, p, _, d) = touch_setup_with(true);
    (s, t, c, p, d)
}

#[allow(clippy::type_complexity)]
fn touch_setup_with(owner: bool) -> (Arc<Storage>, Arc<FakeTouch>, Arc<UnlockCoordinator>, Arc<PhoneService>, Arc<FakeOwner>, tempdir::D) {
    let owner = FakeOwner::new(owner);
    let dir = tempdir::D::new();
    let touch = Arc::new(FakeTouch::default());
    let storage = Storage::open(dir.0.clone(), Arc::new(FileStore::new(dir.0.join("keys")).unwrap()), Arc::new(SecureEnclaveKey)).unwrap().with_biometrics(touch.clone());
    let storage = Arc::new(storage);
    storage.identity("Test Mac").unwrap();
    let svc = PhoneService::new(storage.clone(), Arc::new(NoDisc), Arc::new(NoNotify), true);
    let approvers: Vec<Arc<dyn Approver>> = vec![Arc::new(PhoneApprover::new(svc.clone())), Arc::new(BiometricApprover::new(storage.clone()).unwrap())];
    let coord = Arc::new(UnlockCoordinator::new(storage.clone(), approvers, owner.clone()).with_ttl(Duration::from_secs(3)));
    (storage, touch, coord, svc, owner, dir)
}

fn kinds(s: &Storage, user: &str) -> Vec<String> {
    s.vault_load(user).unwrap().unwrap().slots.into_iter().map(|s| s.kind).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn touch_id_without_a_phone() {
    let (storage, touch, coord, _svc, _d) = touch_setup();
    let offer = |u: &str| coord.offer_key(u, KEY.to_string().into(), "TestBrowser");
    let set = |f: &dyn Fn(&mut Finger)| f(&mut touch.0.lock().unwrap());
    let unlock = || coord.unlock(1, "user-1", "TestBrowser", "me");

    assert_eq!(storage.method(), None);
    assert_eq!(offer("user-1"), Enrollment::Dropped, "nothing chosen yet");
    assert_eq!(coord.status("user-1"), StatusKind::HardwareUnavailable);

    storage.set_method(Some(ApproverKind::LocalBiometric)).unwrap();
    assert_eq!(coord.status("user-1"), StatusKind::NotEnabled);
    assert_eq!(offer("user-1"), Enrollment::Offered);
    assert!(storage.vault_list().is_empty(), "nothing on disk without consent");
    coord.accept_offer("user-1").await.unwrap();
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"]);
    assert_eq!(offer("user-1"), Enrollment::Dropped);
    assert_eq!(coord.status("user-1"), StatusKind::Available);

    set(&|f| f.answer = Some(true));
    let before = storage.vault_load("user-1").unwrap().unwrap();
    assert_eq!(unlock().await.as_deref().map(|s| s.as_str()), Some(KEY));
    assert_ne!(before.slots[0].e_pub, storage.vault_load("user-1").unwrap().unwrap().slots[0].e_pub, "re-wrapped");
    assert_eq!(touch.0.lock().unwrap().prompts, ["unlock Bitwarden (me) in TestBrowser"]);

    set(&|f| f.answer = Some(false));
    assert!(unlock().await.is_none(), "refused");

    // nobody touches the sensor: ends by TTL and takes the prompt off the screen
    set(&|f| { f.answer = None; f.cancelled.clear() });
    assert!(unlock().await.is_none());
    assert_eq!(touch.0.lock().unwrap().cancelled.len(), 1);

    // three requests in a row: each one replaces the one before
    let (a, b, c) = (coord.clone(), coord.clone(), coord.clone());
    let spawn = |c: Arc<UnlockCoordinator>| tokio::spawn(async move { let t = std::time::Instant::now(); (c.unlock(1, "user-1", "B", "me").await.is_some(), t.elapsed()) });
    let first = spawn(a);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let second = spawn(b);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let third = spawn(c);
    for t in [first, second] {
        let (ok, took) = t.await.unwrap();
        assert!(!ok && took < Duration::from_secs(1), "{took:?}");
    }
    set(&|f| f.answer = Some(true));
    assert!(third.await.unwrap().0);

    // keyboard disconnected
    set(&|f| f.state = Some(BiometricState::NoSensor));
    assert_eq!(coord.status("user-1"), StatusKind::HardwareUnavailable);
    assert_eq!(offer("user-2"), Enrollment::Dropped);
    set(&|f| f.state = None);
    assert_eq!(coord.status("user-1"), StatusKind::Available);
}

#[tokio::test(flavor = "multi_thread")]
async fn new_fingerprints_need_consent_again() {
    let (storage, touch, coord, _svc, _d) = touch_setup();
    storage.set_method(Some(ApproverKind::LocalBiometric)).unwrap();
    touch.0.lock().unwrap().answer = Some(true);
    let offer = || coord.offer_key("user-1", KEY.to_string().into(), "B");
    offer();
    coord.accept_offer("user-1").await.unwrap();
    touch.0.lock().unwrap().set = 7;
    let mut events = coord.events();
    assert!(coord.unlock(1, "user-1", "B", "me").await.is_none(), "the old key is dead");
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, UnlockEvent::FingerprintsChanged { .. })), "and the user learns why");
    assert!(coord.change_owner(NewOwner::PairedPhone).await.is_err());
    assert!(touch.0.lock().unwrap().prompts.is_empty(), "and does not even prompt");
    assert_eq!(offer(), Enrollment::Offered, "asked, not replaced silently");
    assert_eq!(coord.pending_offer().unwrap().reason, OfferReason::FingerprintsChanged);
    coord.accept_offer("user-1").await.unwrap();
    assert!(coord.unlock(1, "user-1", "B", "me").await.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_between_phone_and_touch_id() {
    let (storage, touch, coord, svc, owner, _d) = touch_setup_with(false);
    let set = |answer| touch.0.lock().unwrap().answer = Some(answer);
    let offer = || coord.offer_key("user-1", KEY.to_string().into(), "B");

    // the first choice needs the owner of this Mac
    assert!(coord.change_owner(NewOwner::TouchId).await.is_err());
    assert_eq!(storage.method(), None);
    owner.set(true);
    coord.change_owner(NewOwner::TouchId).await.unwrap();
    assert_eq!(owner.asked().len(), 2);
    offer();
    coord.accept_offer("user-1").await.unwrap();

    // a new phone, but the finger says no: nothing changes, and the Mac password does not help
    set(false);
    let mut phone = SimPhone::new("Sim");
    let (r, events) = pair(&svc, &coord, &mut phone).await;
    assert!(r.unwrap_err().contains("rejected"));
    assert!(matches!(&events[..], [.., PairingEvent::Approving { on_mac: false, .. }, PairingEvent::Failed(_)]), "{events:?}");
    assert!(owner.asked().is_empty());
    assert_eq!((storage.method(), kinds(&storage, "user-1")), (Some(ApproverKind::LocalBiometric), vec!["local_bio".to_string()]));
    assert!(storage.load_pairing().unwrap().is_none());

    // with the finger the key moves at once, and the prompt names the phone
    set(true);
    pair(&svc, &coord, &mut phone).await.0.unwrap();
    assert_eq!(touch.0.lock().unwrap().prompts.last().unwrap(), "let iPhone \u{201c}Sim\u{201d} unlock Bitwarden (account user-1) instead of Touch ID");
    assert_eq!((storage.method(), kinds(&storage, "user-1")), (Some(ApproverKind::Phone), vec!["phone".to_string()]));

    // and back, approved by the phone; a connected account needs no question afterwards
    let desktop = unseal_core::hex(&storage.identity("x").unwrap().desktop_id);
    let c = coord.clone();
    let t = tokio::spawn(async move { c.change_owner(NewOwner::TouchId).await });
    let addr = wait_port(&svc).await;
    assert_eq!(phone.unlock(&desktop, addr, true, Duration::from_secs(2)).await.unwrap(), ["ok"]);
    t.await.unwrap().unwrap();
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"]);
    assert_eq!(offer(), Enrollment::Dropped);
    assert_eq!(coord.unlock(1, "user-1", "B", "me").await.as_deref().map(|s| s.as_str()), Some(KEY));

    // pairing the same phone again moves nothing: the owner of this Mac confirms
    coord.change_owner(NewOwner::PairedPhone).await.unwrap();
    owner.asked();
    let (r, events) = pair(&svc, &coord, &mut phone).await;
    r.unwrap();
    assert!(events.iter().any(|e| matches!(e, PairingEvent::Approving { on_mac: true, .. })));
    assert_eq!(owner.asked().len(), 1);
    assert_eq!(kinds(&storage, "user-1"), ["phone"]);

    // unpair: the phone and its slots are gone, nothing is chosen
    storage.clear_pairing().unwrap();
    assert_eq!(storage.method(), None);
    assert!(storage.vault_list().is_empty());
}

/// The question names the kind of the phone as well, and the kind is remembered.
#[tokio::test(flavor = "multi_thread")]
async fn an_android_phone_is_not_called_iphone() {
    let (storage, _touch, coord, svc, owner, _d) = touch_setup_with(true);
    let mut phone = SimPhone::new("Pixel");
    phone.platform = "android".into();
    let (r, events) = pair(&svc, &coord, &mut phone).await;
    r.unwrap();
    let label = "Android phone \u{201c}Pixel\u{201d}";
    assert!(events.iter().any(|e| matches!(e, PairingEvent::Approving { phone, .. } if phone == label)), "{events:?}");
    assert!(owner.asked().iter().any(|q| q.contains(label)));
    assert_eq!(storage.load_pairing().unwrap().unwrap().label(), label);
}

/// Whoever manages to change the record of the chosen way still does not get the key.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_never_moves_silently() {
    let (storage, touch, coord, _svc, owner, _d) = touch_setup_with(true);
    touch.0.lock().unwrap().answer = Some(true);
    let offer = || coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.change_owner(NewOwner::TouchId).await.unwrap();
    offer();
    coord.accept_offer("user-1").await.unwrap();

    let evil = SimPhone::new("Evil");
    let p = unseal_core::PhonePairing { phone_id: vec![1; 16], name: "Evil".into(), kind: unseal_core::PhoneKind::Iphone, p_static_pub: vec![2; 32], p_unlock_pub: evil.p_unlock_pub(), psk_lt: vec![3; 32].into(), k_disc: vec![4; 32].into(), paired_at: 1 };
    storage.save_pairing(&p).unwrap();
    coord.unlock(1, "user-1", "B", "me").await.expect("the old way still opens it");
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"], "an unlock does not hand the key over");
    coord.reset_offers();
    assert_eq!(offer(), Enrollment::Offered);
    assert_eq!(coord.pending_offer().unwrap().reason, OfferReason::OtherOwner("Touch ID".into()));
    owner.set(false);
    owner.asked();
    assert!(coord.accept_offer("user-1").await.is_err());
    assert_eq!(owner.asked().len(), 1);
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"]);
}

/// "Codes match" counts for one connection, and a failure afterwards burns the QR.
#[tokio::test(flavor = "multi_thread")]
async fn confirmation_does_not_pass_to_another_phone() {
    let (storage, _touch, coord, svc, _d) = touch_setup();
    let mut ps = svc.start_pairing(coord.clone()).await.unwrap();
    let qr = ps.qr.clone();
    let q = qr.clone();
    // shows its code, then loses the connection without confirming
    let victim = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(SimPhone::new("Victim").pair(&q, |_| { std::thread::sleep(Duration::from_millis(600)); panic!("connection lost (expected in this test)") })).is_ok()
    });
    let Some(PairingEvent::SasReady { sas, phone_name }) = ps.events.recv().await else { panic!() };
    assert_eq!(phone_name, "Victim");
    assert!(ps.control.confirm(&sas));
    assert!(tokio::task::spawn_blocking(move || victim.join()).await.unwrap().is_err());
    let r = tokio::time::timeout(Duration::from_secs(5), SimPhone::new("Evil").pair(&qr, |_| true)).await.expect("refused quickly");
    assert!(r.is_err(), "{r:?}");
    assert!(matches!(ps.events.recv().await, Some(PairingEvent::Failed(_))));
    assert!(ps.events.recv().await.is_none(), "the pairing window is over");
    assert!(!ps.control.confirm(&sas));
    assert!(storage.load_pairing().unwrap().is_none());
}

/// The request on the screen cannot be swapped by another program.
#[tokio::test(flavor = "multi_thread")]
async fn another_program_cannot_replace_a_request() {
    let (_storage, touch, coord, _svc, _d) = touch_setup();
    coord.change_owner(NewOwner::TouchId).await.unwrap();
    coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.accept_offer("user-1").await.unwrap();
    let ask = |conn, name: &'static str| {
        let c = coord.clone();
        tokio::spawn(async move { c.unlock(conn, "user-1", name, "me").await.is_some() })
    };
    let genuine = ask(1, "Zen");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!ask(2, "Zen").await.unwrap(), "refused at once");
    touch.0.lock().unwrap().answer = Some(true);
    assert!(genuine.await.unwrap(), "the first request is still the one that is answered");
    assert_eq!(touch.0.lock().unwrap().prompts.len(), 1);

    // the browser quits: its question leaves the screen, and nobody jumps in right after it
    touch.0.lock().unwrap().answer = None;
    let gone = ask(1, "Zen");
    tokio::time::sleep(Duration::from_millis(150)).await;
    coord.cancel_conn(2);
    coord.cancel_conn(1);
    assert!(!tokio::time::timeout(Duration::from_secs(1), gone).await.expect("cancelled").unwrap());
    touch.0.lock().unwrap().answer = Some(true);
    assert!(!ask(2, "Zen").await.unwrap());
    assert!(ask(1, "Zen").await.unwrap());
}

/// An open session of a replaced phone is useless.
#[tokio::test(flavor = "multi_thread")]
async fn replaced_phone_loses_its_open_session() {
    let (storage, svc, coord, mut old, _d) = setup().await;
    let desktop = unseal_core::hex(&storage.identity("x").unwrap().desktop_id);
    coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.accept_offer("user-1").await.unwrap();
    let c = coord.clone();
    let t = tokio::spawn(async move { c.unlock(1, "user-1", "B", "me").await.is_some() });
    let addr = wait_port(&svc).await;
    let former = storage.load_pairing().unwrap().unwrap();

    let mut new = former.clone();
    (new.name, new.psk_lt) = ("New".into(), vec![9; 32].into());
    // connected before the change, asks to unpair after it
    let hold = old.hold(&desktop, addr).await.unwrap();
    storage.save_pairing(&new).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(hold.unpair().await.is_err(), "the Mac has closed the connection");
    assert!(!storage.clear_pairing_of(&former).unwrap());
    assert_eq!(storage.load_pairing().unwrap().unwrap().name, "New");
    assert!(old.unpair_from(&desktop, addr).await.is_err());
    coord.cancel_requests();
    assert!(!t.await.unwrap());
    assert!(svc.session_port().is_none());
}

/// A connection that fails the handshake is closed by the Mac, not kept for the peer.
#[tokio::test(flavor = "multi_thread")]
async fn failed_connections_are_closed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_storage, svc, coord, _phone, _d) = setup().await;
    coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.accept_offer("user-1").await.unwrap();
    let c = coord.clone();
    let t = tokio::spawn(async move { c.unlock(1, "user-1", "B", "me").await.is_some() });
    let addr = wait_port(&svc).await;
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(&[0, 3, 1, 2, 3]).await.unwrap();
    let mut buf = vec![];
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await.expect("closed by the Mac");
    // The reading half is closed too: writing fails soon although this side never closed. Single bytes never
    // make a whole frame, which would wake the reader up.
    let mut closed = false;
    for _ in 0..20 {
        closed |= s.write_all(&[0xff]).await.is_err();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(closed, "the socket is still open on the Mac");
    coord.cancel_requests();
    assert!(!t.await.unwrap());
}

#[test]
fn unreadable_config_is_not_replaced() {
    let dir = tempdir::D::new();
    let keys = Arc::new(FileStore::new(dir.0.join("keys")).unwrap());
    let cfg = dir.0.join("config.json");
    let s = Storage::open(dir.0.clone(), keys.clone(), Arc::new(SecureEnclaveKey)).unwrap();
    std::fs::create_dir(&cfg).unwrap(); // reading it fails with something other than "not found"
    assert!(s.identity("Mac").is_err());
    assert!(cfg.is_dir());
}

/// Data of the version before the `owner` record.
#[test]
fn older_data_is_taken_over() {
    let dir = tempdir::D::new();
    let keys = Arc::new(FileStore::new(dir.0.join("keys")).unwrap());
    let h = |b: u8, n: usize| unseal_core::hex(&vec![b; n]);
    let cfg = |m: &str| format!(r#"{{"desktop_id":"{}","name":"Mac","hw_mode":"secure_enclave","created_at":1,"unlock_method":"{m}"}}"#, h(5, 16));
    let phone = format!(r#"{{"phone_id":"{}","name":"Old","p_static_pub":"{}","p_unlock_pub":"{}","paired_at":7}}"#, h(1, 16), h(2, 32), h(3, 65));
    let open = || Storage::open(dir.0.clone(), keys.clone(), Arc::new(SecureEnclaveKey)).unwrap();

    // the files alone are not believed
    std::fs::write(dir.0.join("config.json"), cfg("phone")).unwrap();
    std::fs::write(dir.0.join("phone.json"), &phone).unwrap();
    assert_eq!(open().method(), None);

    keys.put("psk_lt", &[8; 32]).unwrap();
    keys.put("k_disc", &[9; 32]).unwrap();
    let s = open();
    let p = s.load_pairing().unwrap().unwrap();
    assert_eq!((s.method(), p.name.as_str(), p.psk_lt.to_vec(), p.paired_at), (Some(ApproverKind::Phone), "Old", vec![8; 32], 7));
    assert_eq!(s.identity("x").unwrap().desktop_id, vec![5; 16]);
    assert!(!dir.0.join("phone.json").exists() && keys.get("psk_lt").unwrap().is_none());

    // later edits of the files change nothing
    std::fs::write(dir.0.join("config.json"), cfg("touch_id")).unwrap();
    std::fs::write(dir.0.join("phone.json"), phone.replace("Old", "Evil")).unwrap();
    assert_eq!((open().method(), open().load_pairing().unwrap().unwrap().name), (Some(ApproverKind::Phone), "Old".into()));
}

/// A new encryption key of a connected account is noticed, and asked about.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_account_key_is_offered() {
    let (storage, touch, coord, _svc, _d) = touch_setup();
    touch.0.lock().unwrap().answer = Some(true);
    coord.change_owner(NewOwner::TouchId).await.unwrap();
    let offer = |key: &str| coord.offer_key("user-1", key.to_string().into(), "B");
    offer(KEY);
    coord.accept_offer("user-1").await.unwrap();
    assert_eq!(offer(KEY), Enrollment::Dropped);

    let new = KEY.replace("AAEC", "ZZZZ");
    assert_eq!(offer(&new), Enrollment::Offered);
    assert_eq!(coord.pending_offer().unwrap().reason, OfferReason::KeyChanged);
    assert_eq!(coord.unlock(1, "user-1", "B", "me").await.as_deref().map(|s| s.as_str()), Some(KEY), "not replaced without consent");
    coord.accept_offer("user-1").await.unwrap();
    assert_eq!(coord.unlock(1, "user-1", "B", "me").await.as_deref().map(|s| s.as_str()), Some(new.as_str()));

    // a file of an older version learns its tag at the next unlock
    let mut b = storage.vault_load("user-1").unwrap().unwrap();
    b.key_tag = None;
    storage.vault_save(&b).unwrap();
    assert_eq!(offer(KEY), Enrollment::Dropped);
    coord.unlock(1, "user-1", "B", "me").await.unwrap();
    assert_eq!(offer(KEY), Enrollment::Offered);
}

/// Secrets that exist before Unseal is set up are not used.
#[test]
fn prepared_secrets_are_discarded() {
    let d = tempdir::D::new();
    let keys = Arc::new(FileStore::new(d.0.join("keys")).unwrap());
    let open = || Storage::open(d.0.clone(), keys.clone(), Arc::new(SecureEnclaveKey)).unwrap().with_biometrics(Arc::new(FakeTouch::default()));
    for k in ["d_static", "m_se_handle", "m_bio"] {
        keys.put(k, b"planted").unwrap();
    }
    let s = open();
    assert!(keys.get("d_static").unwrap().is_none() && keys.get("m_bio").unwrap().is_none());
    let own = s.identity("Mac").unwrap().d_static_priv;
    s.set_method(Some(ApproverKind::LocalBiometric)).unwrap();
    assert_eq!(*open().identity("Mac").unwrap().d_static_priv, *own, "kept once Unseal is set up");
}

/// Silent connections from the network keep neither the paired phone nor a pairing out.
#[tokio::test(flavor = "multi_thread")]
async fn silent_connections_do_not_block_the_phone() {
    let (storage, svc, coord, mut phone, _d) = setup().await;
    let desktop = unseal_core::hex(&storage.identity("x").unwrap().desktop_id);
    coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.accept_offer("user-1").await.unwrap();
    let c = coord.clone();
    let t = tokio::spawn(async move { c.unlock(1, "user-1", "B", "me").await.is_some() });
    let addr = wait_port(&svc).await;
    let mut silent = vec![];
    for _ in 0..40 {
        silent.push(tokio::net::TcpStream::connect(addr).await.unwrap());
    }
    assert_eq!(phone.unlock(&desktop, addr, true, Duration::from_secs(2)).await.unwrap(), ["ok"]);
    assert!(t.await.unwrap());

    let mut ps = svc.start_pairing(coord.clone()).await.unwrap();
    let q = unseal_proto::qr_decode(ps.qr.clone()).unwrap();
    for _ in 0..40 {
        silent.push(tokio::net::TcpStream::connect(("127.0.0.1", q.port)).await.unwrap());
    }
    let (qr, ctl) = (ps.qr.clone(), ps.control.clone());
    let ui = tokio::spawn(async move {
        while let Some(e) = ps.events.recv().await {
            if let PairingEvent::SasReady { sas, .. } = e {
                ctl.confirm(&sas);
            }
        }
    });
    let t0 = std::time::Instant::now();
    phone.pair(&qr, |_| true).await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(5));
    ui.await.unwrap();
}
