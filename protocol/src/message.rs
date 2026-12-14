use ciborium::value::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::ProtoError;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PendingRequest {
    pub rid: Vec<u8>,
    /// always "unlock" in v1
    pub kind: String,
    pub desktop: String,
    pub browser: String,
    pub account: String,
    pub ttl_ms: u32,
    /// slot id
    pub slot_id: Vec<u8>,
    pub e_pub: Vec<u8>,
}

/// One CBOR message = one Noise transport frame.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Message {
    Hello { proto: u32, app: String, platform: String },
    HelloAck { proto: u32, app: String, name: String },
    PairReq { phone_id: Vec<u8>, name: String, p_unlock: Vec<u8> },
    PairConfirm,
    PairCancel,
    PairAccept { desktop_id: Vec<u8>, name: String, psk_lt: Vec<u8>, k_disc: Vec<u8> },
    PairReject { reason: String },
    GetPending,
    Pending { reqs: Vec<PendingRequest> },
    Approve { rid: Vec<u8>, share: Vec<u8> },
    Deny { rid: Vec<u8> },
    Result { rid: Vec<u8>, status: String },
    Unpair,
    Error { code: String },
}

type Map = Vec<(Value, Value)>;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}
fn b(v: &[u8]) -> Value {
    Value::Bytes(v.to_vec())
}
fn u(n: u64) -> Value {
    Value::Integer(n.into())
}

fn get<'a>(m: &'a Map, key: &str) -> Option<&'a Value> {
    m.iter().find(|(k, _)| matches!(k, Value::Text(s) if s == key)).map(|(_, v)| v)
}
fn req_text(m: &Map, key: &str) -> Result<String, ProtoError> {
    match get(m, key) {
        Some(Value::Text(s)) => Ok(s.clone()),
        _ => Err(ProtoError::Cbor(format!("missing/invalid text field {key}"))),
    }
}
fn req_bytes(m: &Map, key: &str, len: Option<usize>) -> Result<Vec<u8>, ProtoError> {
    match get(m, key) {
        Some(Value::Bytes(v)) if len.map_or(true, |l| l == v.len()) => Ok(v.clone()),
        _ => Err(ProtoError::Cbor(format!("missing/invalid bytes field {key}"))),
    }
}
fn req_u64(m: &Map, key: &str) -> Result<u64, ProtoError> {
    match get(m, key) {
        Some(Value::Integer(i)) => u64::try_from(*i).map_err(|_| ProtoError::Cbor(format!("bad int {key}"))),
        _ => Err(ProtoError::Cbor(format!("missing/invalid int field {key}"))),
    }
}

fn msg_map(tag: &str, mut fields: Map) -> Value {
    let mut m = vec![(t("t"), t(tag))];
    m.append(&mut fields);
    Value::Map(m)
}

fn to_value(msg: &Message) -> Value {
    use Message::*;
    match msg {
        Hello { proto, app, platform } => msg_map(
            "hello",
            vec![(t("proto"), u(*proto as u64)), (t("app"), t(app)), (t("platform"), t(platform))],
        ),
        HelloAck { proto, app, name } => {
            msg_map("hello_ack", vec![(t("proto"), u(*proto as u64)), (t("app"), t(app)), (t("name"), t(name))])
        }
        PairReq { phone_id, name, p_unlock } => msg_map(
            "pair_req",
            vec![(t("phone_id"), b(phone_id)), (t("name"), t(name)), (t("p_unlock"), b(p_unlock))],
        ),
        PairConfirm => msg_map("pair_confirm", vec![]),
        PairCancel => msg_map("pair_cancel", vec![]),
        PairAccept { desktop_id, name, psk_lt, k_disc } => msg_map(
            "pair_accept",
            vec![
                (t("desktop_id"), b(desktop_id)),
                (t("name"), t(name)),
                (t("psk_lt"), b(psk_lt)),
                (t("k_disc"), b(k_disc)),
            ],
        ),
        PairReject { reason } => msg_map("pair_reject", vec![(t("reason"), t(reason))]),
        GetPending => msg_map("get_pending", vec![]),
        Pending { reqs } => msg_map(
            "pending",
            vec![(
                t("reqs"),
                Value::Array(
                    reqs.iter()
                        .map(|r| {
                            Value::Map(vec![
                                (t("rid"), b(&r.rid)),
                                (t("kind"), t(&r.kind)),
                                (t("desktop"), t(&r.desktop)),
                                (t("browser"), t(&r.browser)),
                                (t("account"), t(&r.account)),
                                (t("ttl_ms"), u(r.ttl_ms as u64)),
                                (t("slot_id"), b(&r.slot_id)),
                                (t("e_pub"), b(&r.e_pub)),
                            ])
                        })
                        .collect(),
                ),
            )],
        ),
        Approve { rid, share } => msg_map("approve", vec![(t("rid"), b(rid)), (t("share"), b(share))]),
        Deny { rid } => msg_map("deny", vec![(t("rid"), b(rid))]),
        Result { rid, status } => msg_map("result", vec![(t("rid"), b(rid)), (t("status"), t(status))]),
        Unpair => msg_map("unpair", vec![]),
        Error { code } => msg_map("error", vec![(t("code"), t(code))]),
    }
}

fn from_value(v: &Value) -> Result<Message, ProtoError> {
    use Message::*;
    let m = match v {
        Value::Map(m) => m,
        _ => return Err(ProtoError::Cbor("message is not a map".into())),
    };
    let tag = req_text(m, "t")?;
    Ok(match tag.as_str() {
        "hello" => Hello {
            proto: req_u64(m, "proto")? as u32,
            app: req_text(m, "app")?,
            platform: req_text(m, "platform")?,
        },
        "hello_ack" => HelloAck {
            proto: req_u64(m, "proto")? as u32,
            app: req_text(m, "app")?,
            name: req_text(m, "name")?,
        },
        "pair_req" => PairReq {
            phone_id: req_bytes(m, "phone_id", Some(16))?,
            name: req_text(m, "name")?,
            p_unlock: req_bytes(m, "p_unlock", Some(65))?,
        },
        "pair_confirm" => PairConfirm,
        "pair_cancel" => PairCancel,
        "pair_accept" => PairAccept {
            desktop_id: req_bytes(m, "desktop_id", Some(16))?,
            name: req_text(m, "name")?,
            psk_lt: req_bytes(m, "psk_lt", Some(32))?,
            k_disc: req_bytes(m, "k_disc", Some(32))?,
        },
        "pair_reject" => PairReject { reason: req_text(m, "reason")? },
        "get_pending" => GetPending,
        "pending" => {
            let arr = match get(m, "reqs") {
                Some(Value::Array(a)) => a,
                _ => return Err(ProtoError::Cbor("missing reqs".into())),
            };
            let mut reqs = Vec::new();
            for r in arr {
                let rm = match r {
                    Value::Map(rm) => rm,
                    _ => return Err(ProtoError::Cbor("req is not a map".into())),
                };
                reqs.push(PendingRequest {
                    rid: req_bytes(rm, "rid", Some(16))?,
                    kind: req_text(rm, "kind")?,
                    desktop: req_text(rm, "desktop")?,
                    browser: req_text(rm, "browser")?,
                    account: req_text(rm, "account")?,
                    ttl_ms: req_u64(rm, "ttl_ms")? as u32,
                    slot_id: req_bytes(rm, "slot_id", Some(16))?,
                    e_pub: req_bytes(rm, "e_pub", Some(65))?,
                });
            }
            Pending { reqs }
        }
        "approve" => Approve { rid: req_bytes(m, "rid", Some(16))?, share: req_bytes(m, "share", Some(32))? },
        "deny" => Deny { rid: req_bytes(m, "rid", Some(16))? },
        "result" => Result { rid: req_bytes(m, "rid", Some(16))?, status: req_text(m, "status")? },
        "unpair" => Unpair,
        "error" => Error { code: req_text(m, "code")? },
        other => return Err(ProtoError::UnknownMessage(other.into())),
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn encode_message(mut msg: Message) -> Result<Vec<u8>, ProtoError> {
    // large enough for messages with secrets, so the buffer does not move and leave a copy behind
    let mut out = Vec::with_capacity(1024);
    let mut v = to_value(&msg);
    let r = ciborium::into_writer(&v, &mut out).map_err(|e| ProtoError::Cbor(e.to_string()));
    wipe(&mut v);
    match &mut msg {
        Message::PairAccept { psk_lt, k_disc, .. } => {
            psk_lt.zeroize();
            k_disc.zeroize();
        }
        Message::Approve { share, .. } => share.zeroize(),
        _ => {}
    }
    r.map(|_| out)
}

/// Overwrites the byte strings of a message that has been converted.
fn wipe(v: &mut Value) {
    match v {
        Value::Bytes(b) => b.zeroize(),
        Value::Map(m) => m.iter_mut().for_each(|(_, v)| wipe(v)),
        Value::Array(a) => a.iter_mut().for_each(wipe),
        _ => {}
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn decode_message(bytes: Vec<u8>) -> Result<Message, ProtoError> {
    let bytes = Zeroizing::new(bytes);
    let mut v: Value = ciborium::from_reader(bytes.as_slice()).map_err(|e| ProtoError::Cbor(e.to_string()))?;
    let m = from_value(&v);
    wipe(&mut v);
    m
}
