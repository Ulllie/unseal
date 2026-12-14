//! Native Messaging payload shapes (see clients `ipc-message.ts`).
use bitwarden_ipc::{Endpoint, Source};
use serde::{Deserialize, Serialize};

pub const TYPE_IPC: &str = "bitwarden-ipc-message";
pub const TYPE_FORWARDED: &str = "forwarded-bitwarden-ipc-message";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireMessage {
    pub destination: Endpoint,
    pub payload: Vec<u8>,
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: WireMessage,
    #[serde(rename = "originalSource", default, skip_serializing_if = "Option::is_none")]
    pub original_source: Option<Source>,
}

pub fn connected_json() -> String {
    r#"{"command":"connected"}"#.to_string()
}

pub fn parse(json: &str) -> Result<WireEnvelope, serde_json::Error> {
    serde_json::from_str(json)
}

pub fn ipc_message(msg: WireMessage) -> String {
    serde_json::to_string(&WireEnvelope { kind: TYPE_IPC.into(), message: msg, original_source: None })
        .expect("serializable")
}

pub fn forwarded_message(msg: WireMessage, original_source: Source) -> String {
    serde_json::to_string(&WireEnvelope {
        kind: TYPE_FORWARDED.into(),
        message: msg,
        original_source: Some(original_source),
    })
    .expect("serializable")
}
