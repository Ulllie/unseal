use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ciborium::value::Value;

use crate::ProtoError;

pub const QR_PREFIX: &str = "unseal://pair/v1#";

/// Contents of the pairing QR.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QrPayload {
    pub desktop_id: Vec<u8>,
    pub d_static_pub: Vec<u8>,
    pub psk_qr: Vec<u8>,
    pub addrs: Vec<String>,
    pub port: u16,
    pub exp: u64,
    pub name: String,
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

/// Deterministic encoding: map keys in the order d, k, s, a, p, e, n.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn qr_encode(p: QrPayload) -> Result<String, ProtoError> {
    if p.desktop_id.len() != 16 || p.d_static_pub.len() != 32 || p.psk_qr.len() != 32 {
        return Err(ProtoError::Qr("bad field length".into()));
    }
    let v = Value::Map(vec![
        (t("d"), Value::Bytes(p.desktop_id)),
        (t("k"), Value::Bytes(p.d_static_pub)),
        (t("s"), Value::Bytes(p.psk_qr)),
        (t("a"), Value::Array(p.addrs.into_iter().map(Value::Text).collect())),
        (t("p"), Value::Integer(p.port.into())),
        (t("e"), Value::Integer(p.exp.into())),
        (t("n"), Value::Text(p.name)),
    ]);
    let mut out = Vec::new();
    ciborium::into_writer(&v, &mut out).map_err(|e| ProtoError::Qr(e.to_string()))?;
    Ok(format!("{QR_PREFIX}{}", URL_SAFE_NO_PAD.encode(out)))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn qr_decode(s: String) -> Result<QrPayload, ProtoError> {
    let b64 = s.trim().strip_prefix(QR_PREFIX).ok_or_else(|| ProtoError::Qr("bad prefix".into()))?;
    let raw = URL_SAFE_NO_PAD.decode(b64).map_err(|e| ProtoError::Qr(e.to_string()))?;
    let v: Value = ciborium::from_reader(raw.as_slice()).map_err(|e| ProtoError::Qr(e.to_string()))?;
    let m = match v {
        Value::Map(m) => m,
        _ => return Err(ProtoError::Qr("not a map".into())),
    };
    let get = |k: &str| m.iter().find(|(kk, _)| matches!(kk, Value::Text(s) if s == k)).map(|(_, v)| v);
    let bytes = |k: &str, n: usize| match get(k) {
        Some(Value::Bytes(b)) if b.len() == n => Ok(b.clone()),
        _ => Err(ProtoError::Qr(format!("bad field {k}"))),
    };
    let int = |k: &str| match get(k) {
        Some(Value::Integer(i)) => u64::try_from(*i).map_err(|_| ProtoError::Qr(format!("bad field {k}"))),
        _ => Err(ProtoError::Qr(format!("bad field {k}"))),
    };
    let addrs = match get("a") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::Text(s) => Ok(s.clone()),
                _ => Err(ProtoError::Qr("bad address".into())),
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(ProtoError::Qr("bad field a".into())),
    };
    let port = int("p")?;
    Ok(QrPayload {
        desktop_id: bytes("d", 16)?,
        d_static_pub: bytes("k", 32)?,
        psk_qr: bytes("s", 32)?,
        addrs,
        port: u16::try_from(port).map_err(|_| ProtoError::Qr("bad port".into()))?,
        exp: int("e")?,
        name: match get("n") {
            Some(Value::Text(s)) => s.clone(),
            _ => return Err(ProtoError::Qr("bad field n".into())),
        },
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn qr_is_expired(p: QrPayload, now_unix_seconds: u64) -> bool {
    now_unix_seconds >= p.exp
}
