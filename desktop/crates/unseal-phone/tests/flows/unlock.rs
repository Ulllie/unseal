//! One unlock from the request to the answer, and what the network or another program can do to it.
use super::*;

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

/// The request on the screen cannot be swapped by another program.
#[tokio::test(flavor = "multi_thread")]
async fn another_program_cannot_replace_a_request() {
    let (_storage, touch, coord, _svc, _d) = touch_setup();
    coord.change_holder(NewHolder::Biometrics).await.unwrap();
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
