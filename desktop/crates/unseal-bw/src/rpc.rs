//! RPC request/response types, wire-compatible with `bitwarden-shared-unlock` (wasm module, not usable natively).
use bitwarden_ipc::RpcRequest;
use serde::{Deserialize, Serialize, Serializer};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BiometricsStatus {
    Available,
    UnlockNeeded,
    HardwareUnavailable,
    NotEnabled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetBiometricsStatusRequest {
    pub user_id: String,
}
impl RpcRequest for GetBiometricsStatusRequest {
    type Response = BiometricsStatus;
    const NAME: &str = "GetBiometricsStatus";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnlockBiometricsRequest {
    pub user_id: String,
}

/// `user_key`: base64 of the SDK `SymmetricCryptoKey` (opaque to us). Zeroized on drop.
#[derive(Deserialize)]
pub struct UnlockBiometricsResponse {
    #[serde(default, deserialize_with = "de_secret")]
    pub user_key: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for UnlockBiometricsResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UnlockBiometricsResponse {{ user_key: {} }}", if self.user_key.is_some() { "<redacted>" } else { "None" })
    }
}

fn de_secret<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Zeroizing<String>>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.map(Zeroizing::new))
}

impl Serialize for UnlockBiometricsResponse {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("UnlockBiometricsResponse", 1)?;
        st.serialize_field("user_key", &self.user_key.as_ref().map(|k| k.as_str()))?;
        st.end()
    }
}

impl RpcRequest for UnlockBiometricsRequest {
    type Response = UnlockBiometricsResponse;
    const NAME: &str = "UnlockBiometrics";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthenticateBiometricsRequest;
impl RpcRequest for AuthenticateBiometricsRequest {
    type Response = bool;
    const NAME: &str = "AuthenticateBiometrics";
}

/// `password-manager.shared-unlock.sync`
pub const SYNC_TOPIC: &str = "password-manager.shared-unlock.sync";

#[derive(Deserialize)]
pub struct SharedUnlockSync {
    pub user_id: String,
    pub state: TimestampedLockState,
}
#[derive(Deserialize)]
pub struct TimestampedLockState {
    pub lock_state: LockState,
    pub changed_at: u64,
}
#[derive(Deserialize)]
pub enum LockState {
    Locked,
    Unlocked {
        #[serde(deserialize_with = "de_secret_req")]
        user_key: Zeroizing<String>,
    },
}
fn de_secret_req<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Zeroizing<String>, D::Error> {
    Ok(Zeroizing::new(String::deserialize(d)?))
}
impl bitwarden_ipc::PayloadTypeName for SharedUnlockSync {
    const PAYLOAD_TYPE_NAME: &'static str = SYNC_TOPIC;
}
