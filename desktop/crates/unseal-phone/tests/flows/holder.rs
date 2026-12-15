//! Who holds the keys: Touch ID, the phone, and the questions before a key moves.
use super::*;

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
    assert!(coord.change_holder(NewHolder::PairedPhone).await.is_err());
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
    assert!(coord.change_holder(NewHolder::Biometrics).await.is_err());
    assert_eq!(storage.method(), None);
    owner.set(true);
    coord.change_holder(NewHolder::Biometrics).await.unwrap();
    assert_eq!(owner.asked().len(), 2);
    offer();
    coord.accept_offer("user-1").await.unwrap();

    // a new phone, but the finger says no: nothing changes, and the Mac password does not help
    set(false);
    let mut phone = SimPhone::new("Sim");
    let (r, events) = pair(&svc, &coord, &mut phone).await;
    assert!(r.unwrap_err().contains("rejected"));
    assert!(matches!(&events[..], [.., PairingEvent::Approving { by_owner: false, .. }, PairingEvent::Failed(_)]), "{events:?}");
    assert!(owner.asked().is_empty());
    assert_eq!((storage.method(), kinds(&storage, "user-1")), (Some(ApproverKind::LocalBiometric), vec!["local_bio".to_string()]));
    assert!(storage.load_pairing().unwrap().is_none());

    // with the finger the key moves at once, and the prompt names the phone
    set(true);
    pair(&svc, &coord, &mut phone).await.0.unwrap();
    assert_eq!(touch.0.lock().unwrap().prompts.last().unwrap(), &format!("let iPhone \u{201c}Sim\u{201d} unlock Bitwarden (account user-1) instead of {BIOMETRICS}"));
    assert_eq!((storage.method(), kinds(&storage, "user-1")), (Some(ApproverKind::Phone), vec!["phone".to_string()]));

    // and back, approved by the phone; a connected account needs no question afterwards
    let desktop = unseal_core::hex(&storage.identity("x").unwrap().desktop_id);
    let c = coord.clone();
    let t = tokio::spawn(async move { c.change_holder(NewHolder::Biometrics).await });
    let addr = wait_port(&svc).await;
    assert_eq!(phone.unlock(&desktop, addr, true, Duration::from_secs(2)).await.unwrap(), ["ok"]);
    t.await.unwrap().unwrap();
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"]);
    assert_eq!(offer(), Enrollment::Dropped);
    assert_eq!(coord.unlock(1, "user-1", "B", "me").await.as_deref().map(|s| s.as_str()), Some(KEY));

    // pairing the same phone again moves nothing: the owner of this Mac confirms
    coord.change_holder(NewHolder::PairedPhone).await.unwrap();
    owner.asked();
    let (r, events) = pair(&svc, &coord, &mut phone).await;
    r.unwrap();
    assert!(events.iter().any(|e| matches!(e, PairingEvent::Approving { by_owner: true, .. })));
    assert_eq!(owner.asked().len(), 1);
    assert_eq!(kinds(&storage, "user-1"), ["phone"]);

    // unpair: the phone and its slots are gone, nothing is chosen
    storage.clear_pairing().unwrap();
    assert_eq!(storage.method(), None);
    assert!(storage.vault_list().is_empty());
}

/// Whoever manages to change the record of the chosen way still does not get the key.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_never_moves_silently() {
    let (storage, touch, coord, _svc, owner, _d) = touch_setup_with(true);
    touch.0.lock().unwrap().answer = Some(true);
    let offer = || coord.offer_key("user-1", KEY.to_string().into(), "B");
    coord.change_holder(NewHolder::Biometrics).await.unwrap();
    offer();
    coord.accept_offer("user-1").await.unwrap();

    let evil = SimPhone::new("Evil");
    let p = unseal_core::PhonePairing { phone_id: vec![1; 16], name: "Evil".into(), kind: unseal_core::PhoneKind::Iphone, p_static_pub: vec![2; 32], p_unlock_pub: evil.p_unlock_pub(), psk_lt: vec![3; 32].into(), k_disc: vec![4; 32].into(), paired_at: 1 };
    storage.save_pairing(&p).unwrap();
    coord.unlock(1, "user-1", "B", "me").await.expect("the old way still opens it");
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"], "an unlock does not hand the key over");
    coord.reset_offers();
    assert_eq!(offer(), Enrollment::Offered);
    assert_eq!(coord.pending_offer().unwrap().reason, OfferReason::OtherHolder(BIOMETRICS.into()));
    owner.set(false);
    owner.asked();
    assert!(coord.accept_offer("user-1").await.is_err());
    assert_eq!(owner.asked().len(), 1);
    assert_eq!(kinds(&storage, "user-1"), ["local_bio"]);
}

/// A new encryption key of a connected account is noticed, and asked about.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_account_key_is_offered() {
    let (storage, touch, coord, _svc, _d) = touch_setup();
    touch.0.lock().unwrap().answer = Some(true);
    coord.change_holder(NewHolder::Biometrics).await.unwrap();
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
