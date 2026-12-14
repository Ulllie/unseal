//! VaultBlob v2.
//!
//! ```text
//! blob  = CBOR{ v:2, bw_user_id, desktop_id, created_at, slots:[slot], key_tag? }
//! slot  = { slot_id(16), kind, recipient, e_pub(65), nonce(12), ct }
//! kind  = "phone"     recipient = { phone_id, p_unlock_pub, m_se_pub }   ikm = share_p || Z_m
//!       | "local_bio" recipient = { m_bio_pub }                          ikm = Z_bio
//! aad   = u32be(len(header_cbor)) || header_cbor || slot_meta_cbor        (slot_meta = slot without ct)
//! KEK   = HKDF-SHA256(ikm, salt = slot_id, info = "unseal/v2/kek" || kind || SHA256(aad))
//! ct    = AES-256-GCM(KEK, nonce, user_key_bytes, aad)
//! ```
//! Wrapping needs only public keys. Unwrapping a phone slot needs the phone's `share_p` and the Mac's `Z_m`;
//! a local_bio slot needs `Z_bio`, which this computer's Secure Enclave computes only after Touch ID.
use aes_gcm::{aead::Aead, aead::Payload, Aes256Gcm, KeyInit, Nonce};
use ciborium::value::Value;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::{
    ecdh::diffie_hellman,
    elliptic_curve::sec1::ToEncodedPoint,
    PublicKey, SecretKey,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("malformed blob: {0}")]
    Malformed(String),
    #[error("slot not found")]
    NoSlot,
    #[error("decryption failed")]
    DecryptFailed,
    #[error("invalid key material: {0}")]
    BadKey(String),
    #[error("unsupported slot kind: {0}")]
    Unsupported(String),
}

pub const BLOB_VERSION: u64 = 2;
pub const KIND_PHONE: &str = "phone";
/// Touch ID on this computer.
pub const KIND_LOCAL_BIO: &str = "local_bio";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub bw_user_id: String,
    pub desktop_id: Vec<u8>,
    pub created_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recipient {
    Phone { phone_id: Vec<u8>, p_unlock_pub: Vec<u8>, m_se_pub: Vec<u8> },
    LocalBio { m_bio_pub: Vec<u8> },
    /// Unknown kind: opaque CBOR of the recipient map is preserved.
    Other(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub slot_id: Vec<u8>,
    pub kind: String,
    pub recipient: Recipient,
    pub e_pub: Vec<u8>,
    pub nonce: Vec<u8>,
    pub ct: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultBlob {
    pub header: Header,
    pub slots: Vec<Slot>,
    /// `key_tag` of the wrapped key, to notice that the account has a new one. Missing in older files.
    /// Not authenticated: whoever edits it causes a question, nothing else.
    pub key_tag: Option<Vec<u8>>,
}

/// Recognizes `user_key` without revealing it: the key is random and at least 256 bits long, so it
/// cannot be guessed from the tag.
pub fn key_tag(header: &Header, user_key: &[u8]) -> Vec<u8> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(user_key).expect("any length");
    mac.update(b"unseal/v2/key-tag");
    mac.update(&cbor(&header_value(header)));
    mac.finalize().into_bytes()[..16].to_vec()
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}
fn b(v: &[u8]) -> Value {
    Value::Bytes(v.to_vec())
}
fn cbor(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(v, &mut out).expect("cbor");
    out
}

fn header_value(h: &Header) -> Value {
    Value::Map(vec![
        (t("v"), Value::Integer(BLOB_VERSION.into())),
        (t("bw_user_id"), t(&h.bw_user_id)),
        (t("desktop_id"), b(&h.desktop_id)),
        (t("created_at"), Value::Integer(h.created_at.into())),
    ])
}

fn recipient_value(r: &Recipient) -> Value {
    match r {
        Recipient::Phone { phone_id, p_unlock_pub, m_se_pub } => Value::Map(vec![
            (t("phone_id"), b(phone_id)),
            (t("p_unlock_pub"), b(p_unlock_pub)),
            (t("m_se_pub"), b(m_se_pub)),
        ]),
        Recipient::LocalBio { m_bio_pub } => Value::Map(vec![(t("m_bio_pub"), b(m_bio_pub))]),
        Recipient::Other(raw) => ciborium::from_reader(raw.as_slice()).unwrap_or(Value::Null),
    }
}

fn slot_meta_value(s: &Slot) -> Value {
    Value::Map(vec![
        (t("slot_id"), b(&s.slot_id)),
        (t("kind"), t(&s.kind)),
        (t("recipient"), recipient_value(&s.recipient)),
        (t("e_pub"), b(&s.e_pub)),
        (t("nonce"), b(&s.nonce)),
    ])
}

fn aad(h: &Header, s: &Slot) -> Vec<u8> {
    let hc = cbor(&header_value(h));
    let mut a = (hc.len() as u32).to_be_bytes().to_vec();
    a.extend_from_slice(&hc);
    a.extend_from_slice(&cbor(&slot_meta_value(s)));
    a
}

impl VaultBlob {
    pub fn to_bytes(&self) -> Vec<u8> {
        let slots = self
            .slots
            .iter()
            .map(|s| {
                let mut m = match slot_meta_value(s) {
                    Value::Map(m) => m,
                    _ => unreachable!(),
                };
                m.push((t("ct"), b(&s.ct)));
                Value::Map(m)
            })
            .collect();
        let mut h = match header_value(&self.header) {
            Value::Map(m) => m,
            _ => unreachable!(),
        };
        h.push((t("slots"), Value::Array(slots)));
        if let Some(tag) = &self.key_tag {
            h.push((t("key_tag"), b(tag)));
        }
        cbor(&Value::Map(h))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        let v: Value = ciborium::from_reader(bytes).map_err(|e| CryptoError::Malformed(e.to_string()))?;
        let m = match v {
            Value::Map(m) => m,
            _ => return Err(CryptoError::Malformed("not a map".into())),
        };
        let get = |m: &Vec<(Value, Value)>, k: &str| m.iter().find(|(kk, _)| matches!(kk, Value::Text(s) if s == k)).map(|(_, v)| v.clone());
        let bytes_of = |m: &Vec<(Value, Value)>, k: &str| match get(m, k) {
            Some(Value::Bytes(b)) => Ok(b),
            _ => Err(CryptoError::Malformed(format!("field {k}"))),
        };
        let text_of = |m: &Vec<(Value, Value)>, k: &str| match get(m, k) {
            Some(Value::Text(s)) => Ok(s),
            _ => Err(CryptoError::Malformed(format!("field {k}"))),
        };
        match get(&m, "v") {
            Some(Value::Integer(i)) if u64::try_from(i).ok() == Some(BLOB_VERSION) => {}
            _ => return Err(CryptoError::Malformed("unsupported version".into())),
        }
        let created_at = match get(&m, "created_at") {
            Some(Value::Integer(i)) => u64::try_from(i).map_err(|_| CryptoError::Malformed("created_at".into()))?,
            _ => return Err(CryptoError::Malformed("created_at".into())),
        };
        let header = Header { bw_user_id: text_of(&m, "bw_user_id")?, desktop_id: bytes_of(&m, "desktop_id")?, created_at };
        let mut slots = Vec::new();
        if let Some(Value::Array(arr)) = get(&m, "slots") {
            for sv in arr {
                let sm = match sv {
                    Value::Map(sm) => sm,
                    _ => return Err(CryptoError::Malformed("slot".into())),
                };
                let kind = text_of(&sm, "kind")?;
                let rv = get(&sm, "recipient").ok_or_else(|| CryptoError::Malformed("recipient".into()))?;
                let fields = || match &rv {
                    Value::Map(rm) => Ok(rm),
                    _ => Err(CryptoError::Malformed("recipient".into())),
                };
                let recipient = match kind.as_str() {
                    KIND_PHONE => {
                        let rm = fields()?;
                        Recipient::Phone { phone_id: bytes_of(rm, "phone_id")?, p_unlock_pub: bytes_of(rm, "p_unlock_pub")?, m_se_pub: bytes_of(rm, "m_se_pub")? }
                    }
                    KIND_LOCAL_BIO => Recipient::LocalBio { m_bio_pub: bytes_of(fields()?, "m_bio_pub")? },
                    _ => Recipient::Other(cbor(&rv)),
                };
                slots.push(Slot {
                    slot_id: bytes_of(&sm, "slot_id")?,
                    kind,
                    recipient,
                    e_pub: bytes_of(&sm, "e_pub")?,
                    nonce: bytes_of(&sm, "nonce")?,
                    ct: bytes_of(&sm, "ct")?,
                });
            }
        }
        let key_tag = match get(&m, "key_tag") {
            Some(Value::Bytes(b)) => Some(b),
            _ => None,
        };
        Ok(Self { header, slots, key_tag })
    }

    /// Remove all slots of a kind (unpair / phone replaced). Returns true if anything was removed.
    pub fn remove_kind(&mut self, kind: &str) -> bool {
        let n = self.slots.len();
        self.slots.retain(|s| s.kind != kind);
        n != self.slots.len()
    }
}

fn rand<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("os rng");
    b
}

fn pubkey(bytes: &[u8]) -> Result<PublicKey, CryptoError> {
    PublicKey::from_sec1_bytes(bytes).map_err(|e| CryptoError::BadKey(e.to_string()))
}

fn derive_kek(ikm: &[u8], slot_id: &[u8], kind: &str, aad: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut info = b"unseal/v2/kek".to_vec();
    info.extend_from_slice(kind.as_bytes());
    info.extend_from_slice(&Sha256::digest(aad));
    let hk = Hkdf::<Sha256>::new(Some(slot_id), ikm);
    let mut kek = Zeroizing::new([0u8; 32]);
    hk.expand(&info, &mut *kek).expect("32 bytes");
    kek
}

/// Create a fresh `phone` slot for `user_key` (opaque bytes, e.g. the base64 string). Public keys only.
pub fn wrap_phone_slot(
    header: &Header,
    phone_id: &[u8],
    p_unlock_pub: &[u8],
    m_se_pub: &[u8],
    user_key: &[u8],
) -> Result<Slot, CryptoError> {
    let p_pk = pubkey(p_unlock_pub)?;
    let m_pk = pubkey(m_se_pub)?;
    let e_sk = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let e_pub = e_sk.public_key().to_encoded_point(false).as_bytes().to_vec();
    let slot_id = rand::<16>().to_vec();
    let z_p = diffie_hellman(e_sk.to_nonzero_scalar(), p_pk.as_affine());
    let z_m = diffie_hellman(e_sk.to_nonzero_scalar(), m_pk.as_affine());
    let share = Zeroizing::new(
        unseal_proto::phone_share(z_p.raw_secret_bytes().to_vec(), slot_id.clone(), header.desktop_id.clone(), phone_id.to_vec(), p_unlock_pub.to_vec(), e_pub.clone())
            .map_err(|e| CryptoError::BadKey(e.to_string()))?,
    );
    let mut slot = Slot {
        slot_id,
        kind: KIND_PHONE.into(),
        recipient: Recipient::Phone { phone_id: phone_id.to_vec(), p_unlock_pub: p_unlock_pub.to_vec(), m_se_pub: m_se_pub.to_vec() },
        e_pub,
        nonce: rand::<12>().to_vec(),
        ct: vec![],
    };
    let mut ikm = Zeroizing::new(share.to_vec());
    ikm.extend_from_slice(z_m.raw_secret_bytes());
    seal(header, &mut slot, &ikm, user_key)?;
    Ok(slot)
}

/// Create a fresh `local_bio` slot for `user_key`. Only the public half of the Touch ID key is needed.
pub fn wrap_bio_slot(header: &Header, m_bio_pub: &[u8], user_key: &[u8]) -> Result<Slot, CryptoError> {
    let pk = pubkey(m_bio_pub)?;
    let e_sk = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let z = diffie_hellman(e_sk.to_nonzero_scalar(), pk.as_affine());
    let mut slot = Slot {
        slot_id: rand::<16>().to_vec(),
        kind: KIND_LOCAL_BIO.into(),
        recipient: Recipient::LocalBio { m_bio_pub: m_bio_pub.to_vec() },
        e_pub: e_sk.public_key().to_encoded_point(false).as_bytes().to_vec(),
        nonce: rand::<12>().to_vec(),
        ct: vec![],
    };
    seal(header, &mut slot, z.raw_secret_bytes(), user_key)?;
    Ok(slot)
}

fn seal(header: &Header, slot: &mut Slot, ikm: &[u8], user_key: &[u8]) -> Result<(), CryptoError> {
    let a = aad(header, slot);
    let kek = derive_kek(ikm, &slot.slot_id, &slot.kind, &a);
    slot.ct = Aes256Gcm::new_from_slice(&*kek)
        .expect("32")
        .encrypt(Nonce::from_slice(&slot.nonce), Payload { msg: user_key, aad: &a })
        .map_err(|_| CryptoError::DecryptFailed)?;
    Ok(())
}

fn open(header: &Header, slot: &Slot, ikm: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let a = aad(header, slot);
    let kek = derive_kek(ikm, &slot.slot_id, &slot.kind, &a);
    let pt = Aes256Gcm::new_from_slice(&*kek)
        .expect("32")
        .decrypt(Nonce::from_slice(&slot.nonce), Payload { msg: &slot.ct, aad: &a })
        .map_err(|_| CryptoError::DecryptFailed)?;
    Ok(Zeroizing::new(pt))
}

/// Open a local_bio slot. `z_bio` is ECDH(M_bio, slot.e_pub), released by the Secure Enclave after Touch ID.
pub fn unwrap_bio_slot(header: &Header, slot: &Slot, z_bio: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if slot.kind != KIND_LOCAL_BIO {
        return Err(CryptoError::Unsupported(slot.kind.clone()));
    }
    if z_bio.len() != 32 {
        return Err(CryptoError::BadKey("shared secret must be 32 bytes".into()));
    }
    open(header, slot, z_bio)
}

/// Open a phone slot. `share_p` comes from the phone; `z_m` is the Mac's ECDH(M_se, slot.e_pub).
pub fn unwrap_phone_slot(header: &Header, slot: &Slot, share_p: &[u8], z_m: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if slot.kind != KIND_PHONE {
        return Err(CryptoError::Unsupported(slot.kind.clone()));
    }
    if share_p.len() != 32 {
        return Err(CryptoError::BadKey("share must be 32 bytes".into()));
    }
    let mut ikm = Zeroizing::new(share_p.to_vec());
    ikm.extend_from_slice(z_m);
    open(header, slot, &ikm)
}

/// Sanity check of the 65-byte pubkey fields of a request's `e_pub`.
pub fn validate_pub(bytes: &[u8]) -> Result<(), CryptoError> {
    pubkey(bytes).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kp() -> (SecretKey, Vec<u8>) {
        let sk = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let p = sk.public_key().to_encoded_point(false).as_bytes().to_vec();
        (sk, p)
    }

    /// Phone side as the sim/iOS does it: Z_p = ECDH(P_unlock, e_pub) -> phone_share.
    fn phone_side(p_sk: &SecretKey, slot: &Slot, header: &Header, phone_id: &[u8], p_pub: &[u8]) -> Vec<u8> {
        let z = diffie_hellman(p_sk.to_nonzero_scalar(), pubkey(&slot.e_pub).unwrap().as_affine());
        unseal_proto::phone_share(z.raw_secret_bytes().to_vec(), slot.slot_id.clone(), header.desktop_id.clone(), phone_id.to_vec(), p_pub.to_vec(), slot.e_pub.clone()).unwrap()
    }

    #[test]
    fn roundtrip_tamper_and_serialize() {
        let header = Header { bw_user_id: "u1".into(), desktop_id: vec![9; 16], created_at: 1 };
        let (p_sk, p_pub) = kp();
        let (m_sk, m_pub) = kp();
        let phone_id = vec![3u8; 16];
        let slot = wrap_phone_slot(&header, &phone_id, &p_pub, &m_pub, b"USER-KEY-B64").unwrap();
        let blob = VaultBlob { header: header.clone(), slots: vec![slot.clone()], key_tag: Some(key_tag(&header, b"USER-KEY-B64")) };
        let back = VaultBlob::from_bytes(&blob.to_bytes()).unwrap();
        assert_eq!(back, blob);
        assert_ne!(blob.key_tag, Some(key_tag(&header, b"OTHER-KEY")));

        let share = phone_side(&p_sk, &slot, &header, &phone_id, &p_pub);
        let zm = diffie_hellman(m_sk.to_nonzero_scalar(), pubkey(&slot.e_pub).unwrap().as_affine());
        let mut zmb = [0u8; 32];
        zmb.copy_from_slice(zm.raw_secret_bytes());
        assert_eq!(&**unwrap_phone_slot(&header, &slot, &share, &zmb).unwrap(), b"USER-KEY-B64");

        // wrong phone share / wrong Mac share / tampered metadata / tampered header all fail
        assert!(unwrap_phone_slot(&header, &slot, &[0u8; 32], &zmb).is_err());
        assert!(unwrap_phone_slot(&header, &slot, &share, &[1u8; 32]).is_err());
        let mut s2 = slot.clone();
        s2.kind = KIND_LOCAL_BIO.into();
        assert!(unwrap_phone_slot(&header, &s2, &share, &zmb).is_err());
        let mut s3 = slot.clone();
        if let Recipient::Phone { phone_id, .. } = &mut s3.recipient {
            phone_id[0] ^= 1;
        }
        assert!(unwrap_phone_slot(&header, &s3, &share, &zmb).is_err());
        let mut h2 = header.clone();
        h2.bw_user_id = "other".into();
        assert!(unwrap_phone_slot(&h2, &slot, &share, &zmb).is_err());
    }

    #[test]
    fn rewrap_changes_everything() {
        let header = Header { bw_user_id: "u1".into(), desktop_id: vec![9; 16], created_at: 1 };
        let (p_sk, p_pub) = kp();
        let (_m_sk, m_pub) = kp();
        let phone_id = vec![3u8; 16];
        let a = wrap_phone_slot(&header, &phone_id, &p_pub, &m_pub, b"K").unwrap();
        let b = wrap_phone_slot(&header, &phone_id, &p_pub, &m_pub, b"K").unwrap();
        assert_ne!(a.e_pub, b.e_pub);
        assert_ne!(a.ct, b.ct);
        // an old share is useless against the new slot
        let old_share = phone_side(&p_sk, &a, &header, &phone_id, &p_pub);
        let new_share = phone_side(&p_sk, &b, &header, &phone_id, &p_pub);
        assert_ne!(old_share, new_share);
    }

    #[test]
    fn bio_slot_roundtrip_and_tamper() {
        let header = Header { bw_user_id: "u1".into(), desktop_id: vec![9; 16], created_at: 1 };
        let (sk, pk) = kp();
        let slot = wrap_bio_slot(&header, &pk, b"USER-KEY-B64").unwrap();
        let blob = VaultBlob::from_bytes(&VaultBlob { header: header.clone(), slots: vec![slot.clone()], key_tag: None }.to_bytes()).unwrap();
        assert_eq!(blob.slots[0], slot);
        let z = diffie_hellman(sk.to_nonzero_scalar(), pubkey(&slot.e_pub).unwrap().as_affine());
        assert_eq!(&**unwrap_bio_slot(&header, &slot, z.raw_secret_bytes()).unwrap(), b"USER-KEY-B64");
        assert!(unwrap_bio_slot(&header, &slot, &[0u8; 32]).is_err());
        let mut other = slot.clone();
        other.recipient = Recipient::LocalBio { m_bio_pub: kp().1 };
        assert!(unwrap_bio_slot(&header, &other, z.raw_secret_bytes()).is_err());
        assert!(unwrap_phone_slot(&header, &slot, z.raw_secret_bytes(), &[0; 32]).is_err());
        let mut h2 = header.clone();
        h2.bw_user_id = "other".into();
        assert!(unwrap_bio_slot(&h2, &slot, z.raw_secret_bytes()).is_err());
    }

    #[test]
    fn unknown_kind_preserved() {
        let header = Header { bw_user_id: "u".into(), desktop_id: vec![0; 16], created_at: 0 };
        let rec = cbor(&Value::Map(vec![(t("something"), b(&[4; 65]))]));
        let blob = VaultBlob {
            header,
            slots: vec![Slot { slot_id: vec![1; 16], kind: "future".into(), recipient: Recipient::Other(rec), e_pub: vec![4; 65], nonce: vec![0; 12], ct: vec![1, 2, 3] }],
            key_tag: None,
        };
        assert_eq!(VaultBlob::from_bytes(&blob.to_bytes()).unwrap(), blob);
    }
}
