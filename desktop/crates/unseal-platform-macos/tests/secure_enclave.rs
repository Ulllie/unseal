//! Secure Enclave via CryptoKit shim from an ad-hoc signed cargo test binary.
use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use unseal_platform::{HardwareKey, HardwareKeyMode, SecureKeyStore, SoftwareKey};
use unseal_platform_macos::*;

#[test]
fn se_create_restore_ecdh() {
    SecureEnclaveKey::probe().expect("Secure Enclave probe");
    let k = SecureEnclaveKey;
    let (h, pubk) = k.create().unwrap();
    assert_eq!(pubk.len(), 65);
    assert_eq!(k.public(&h).unwrap(), pubk, "restore from dataRepresentation");
    let peer = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let z = k.ecdh(&h, peer.public_key().to_encoded_point(false).as_bytes()).unwrap();
    let z2 = diffie_hellman(peer.to_nonzero_scalar(), PublicKey::from_sec1_bytes(&pubk).unwrap().as_affine());
    assert_eq!(z2.raw_secret_bytes().as_slice(), z.as_slice(), "raw X coordinate equals RustCrypto raw_secret_bytes");
    println!("handle blob len = {}", h.len());
}

#[test]
fn keychain_roundtrip() {
    let ks = KeychainStore::default();
    ks.put("unseal-test-item", b"hello").unwrap();
    assert_eq!(ks.get("unseal-test-item").unwrap().unwrap().as_slice(), b"hello");
    ks.delete("unseal-test-item").unwrap();
    assert!(ks.get("unseal-test-item").unwrap().is_none());
}

#[test]
fn fallback_key_matches_contract() {
    let k = SoftwareKey(HardwareKeyMode::KeychainFallback);
    let (h, pubk) = k.create().unwrap();
    let peer = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let z = k.ecdh(&h, peer.public_key().to_encoded_point(false).as_bytes()).unwrap();
    let z2 = diffie_hellman(peer.to_nonzero_scalar(), PublicKey::from_sec1_bytes(&pubk).unwrap().as_affine());
    assert_eq!(z2.raw_secret_bytes().as_slice(), z.as_slice());
}

#[test]
fn dnssd_registers() {
    use unseal_platform::Discovery;
    let h = DnsSd.advertise("deadbeef", 51999, &[("v", "1"), ("t", "0011223344556677")]).unwrap();
    let out = std::process::Command::new("timeout").args(["3", "dns-sd", "-B", "_unseal._tcp", "local."]).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    println!("{s}");
    assert!(s.contains("deadbeef"), "service not visible via dns-sd -B");
    // the service points to a random host with an address, not to the name of this Mac
    let run = |args: &[&str]| String::from_utf8_lossy(&std::process::Command::new("timeout").args(["3", "dns-sd"]).args(args).output().unwrap().stdout).to_string();
    let found = run(&["-L", "deadbeef", "_unseal._tcp", "local."]);
    let host = found.split("can be reached at ").nth(1).and_then(|r| r.split(':').next()).expect("resolved").to_string();
    let label = host.trim_end_matches('.').trim_end_matches(".local");
    assert!(label.len() == 16 && label.bytes().all(|b| b.is_ascii_hexdigit()), "{host}");
    let addrs = run(&["-G", "v4v6", &host]);
    println!("{addrs}");
    assert!(addrs.lines().any(|l| l.contains("Add") && l.contains(&host)), "host has an address");
    drop(h);
}
