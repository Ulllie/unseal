//! What is on disk and in the key store.
use super::*;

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
