use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::ProtoError;

/// SAS = u32be(HKDF-SHA256(ikm = handshake_hash, salt = "", info = "unseal/v1/sas", L = 4)) mod 1_000_000,
/// formatted `123 456`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn sas_from_handshake_hash(handshake_hash: Vec<u8>) -> String {
    let hk = Hkdf::<Sha256>::new(None, &handshake_hash);
    let mut out = [0u8; 4];
    hk.expand(b"unseal/v1/sas", &mut out).expect("4 bytes");
    let n = u32::from_be_bytes(out) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// share = HKDF-SHA256(ikm = Z_p, salt = slot_id,
///   info = "unseal/v1/phone-share" || desktop_id || phone_id || P_unlock_pub || e_pub, L = 32).
/// The phone passes only `Z_p` (raw 32-byte ECDH X coordinate) plus context. `Z_p` is not zeroized
/// here (caller owns it), the intermediate buffers are.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn phone_share(
    z_p: Vec<u8>,
    slot_id: Vec<u8>,
    desktop_id: Vec<u8>,
    phone_id: Vec<u8>,
    p_unlock_pub: Vec<u8>,
    e_pub: Vec<u8>,
) -> Result<Vec<u8>, ProtoError> {
    if z_p.len() != 32 {
        return Err(ProtoError::InvalidArgument("z_p must be 32 bytes".into()));
    }
    if slot_id.len() != 16 || desktop_id.len() != 16 || phone_id.len() != 16 {
        return Err(ProtoError::InvalidArgument("ids must be 16 bytes".into()));
    }
    if p_unlock_pub.len() != 65 || e_pub.len() != 65 {
        return Err(ProtoError::InvalidArgument("public keys must be 65 bytes (SEC1 uncompressed)".into()));
    }
    let mut info = Vec::with_capacity(21 + 16 + 16 + 65 + 65);
    info.extend_from_slice(b"unseal/v1/phone-share");
    info.extend_from_slice(&desktop_id);
    info.extend_from_slice(&phone_id);
    info.extend_from_slice(&p_unlock_pub);
    info.extend_from_slice(&e_pub);
    let hk = Hkdf::<Sha256>::new(Some(&slot_id), &z_p);
    let mut out = vec![0u8; 32];
    hk.expand(&info, &mut out).expect("32 bytes");
    info.zeroize();
    Ok(out)
}

fn hmac8(key: &[u8], data: &[u8]) -> String {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac accepts any key length");
    m.update(data);
    let tag = m.finalize().into_bytes();
    hex(&tag[..8])
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Session mDNS tag: first 8 bytes (16 hex) of HMAC-SHA256(k_disc, "unseal/v1/disc" || u64be(floor(t/600))).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn session_disc_tag(k_disc: Vec<u8>, unix_seconds: u64) -> String {
    session_tag_for_window(&k_disc, unix_seconds / 600)
}

fn session_tag_for_window(k: &[u8], window: u64) -> String {
    let mut data = b"unseal/v1/disc".to_vec();
    data.extend_from_slice(&window.to_be_bytes());
    hmac8(k, &data)
}

/// The three tags (windows -1, 0, +1) a phone should accept at `unix_seconds`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn session_disc_tag_windows(k_disc: Vec<u8>, unix_seconds: u64) -> Vec<String> {
    let w = unix_seconds / 600;
    [w.saturating_sub(1), w, w + 1].iter().map(|w| session_tag_for_window(&k_disc, *w)).collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn session_disc_tag_matches(k_disc: Vec<u8>, unix_seconds: u64, tag: String) -> bool {
    session_disc_tag_windows(k_disc, unix_seconds).iter().any(|t| t.eq_ignore_ascii_case(&tag))
}

/// Pairing mDNS tag: first 8 bytes (16 hex) of HMAC-SHA256(psk_qr, "unseal/v1/pair-disc").
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn pair_disc_tag(psk_qr: Vec<u8>) -> String {
    hmac8(&psk_qr, b"unseal/v1/pair-disc")
}

/// CSPRNG bytes (for ids, PSKs, instance names).
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn random_bytes(n: u32) -> Vec<u8> {
    let mut v = vec![0u8; n as usize];
    getrandom::getrandom(&mut v).expect("os rng");
    v
}
