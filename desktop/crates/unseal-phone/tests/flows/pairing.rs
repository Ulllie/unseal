//! Connecting a phone, and replacing it.
use super::*;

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
