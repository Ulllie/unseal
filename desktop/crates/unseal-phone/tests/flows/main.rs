//! In-process end-to-end: pairing (QR+SAS) -> enrollment -> unlock via real TCP/Noise with phone-sim,
//! on a Mac with the real Secure Enclave, dev file key store. Covers `unseal-core` as well as `unseal-phone`.
//! Here: the stand-ins and the set-up; the tests are in the modules.
mod holder;
mod pairing;
mod storage;
mod unlock;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use phone_sim::SimPhone;
use unseal_core::{Approver, ApproverKind, BiometricApprover, Enrollment, NewHolder, OfferReason, StatusKind, Storage, UnlockCoordinator, UnlockEvent};
use unseal_phone::{PairingEvent, PhoneApprover, PhoneService};
use unseal_platform::{words::BIOMETRICS, BiometricKey, BiometricState, Discovery, FileStore, HardwareKey, HardwareKeyMode, Notifier, OwnerCheck, PlatformError, SecureKeyStore, SoftwareKey};
use zeroize::Zeroizing;

const SOFTWARE: SoftwareKey = SoftwareKey(HardwareKeyMode::KeychainFallback);

/// `M_se`: the real chip where the tests can use it.
#[cfg(target_os = "macos")]
fn chip() -> Arc<dyn HardwareKey> {
    Arc::new(unseal_platform_macos::SecureEnclaveKey)
}
#[cfg(not(target_os = "macos"))]
fn chip() -> Arc<dyn HardwareKey> {
    Arc::new(SOFTWARE)
}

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
    let storage = Arc::new(Storage::open(dir.0.clone(), Arc::new(FileStore::new(dir.0.join("keys")).unwrap()), chip()).unwrap());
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
        SOFTWARE.create()
    }
    fn ecdh(&self, handle: &[u8], peer_pub: &[u8], reason: &str, prompt: u64) -> Result<Zeroizing<[u8; 32]>, PlatformError> {
        self.0.lock().unwrap().prompts.push(reason.into());
        loop {
            let f = self.0.lock().unwrap();
            if f.cancelled.contains(&prompt) || f.answer == Some(false) {
                return Err(PlatformError::Unavailable("cancelled".into()));
            }
            if f.answer == Some(true) {
                return SOFTWARE.ecdh(handle, peer_pub);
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
    let storage = Storage::open(dir.0.clone(), Arc::new(FileStore::new(dir.0.join("keys")).unwrap()), chip()).unwrap().with_biometrics(touch.clone());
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
