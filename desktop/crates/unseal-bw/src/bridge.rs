use std::{collections::HashMap, sync::Arc, time::Duration};

use bitwarden_ipc::{
    discover::{DiscoverHandler, DiscoverResponse},
    HostId, IpcClient, IpcClientExt, IpcClientImpl, InMemorySessionRepository, NoiseCryptoProvider,
    NoiseCryptoProviderState, RpcHandler, RpcRequestInfo, Source,
};
use tokio::sync::RwLock;
use zeroize::Zeroizing;

use crate::{
    backend::HostBackend,
    rpc::{
        AuthenticateBiometricsRequest, BiometricsStatus, GetBiometricsStatusRequest, LockState,
        SharedUnlockSync, UnlockBiometricsRequest, UnlockBiometricsResponse,
    },
};

/// Hard cap for `UnlockBiometrics` handling. The extension aborts at 60 s; the provider is expected
/// to answer by its own 50 s TTL, this is a safety net so `{user_key: null}` always arrives first.
pub const UNLOCK_HARD_CAP: Duration = Duration::from_secs(55);
/// `GetBiometricsStatus` must be answered locally; the extension aborts at 500 ms.
pub const STATUS_HARD_CAP: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy)]
pub struct RequestCtx {
    /// nm-host connection id the request came from
    pub host_id: i32,
}

pub enum SyncState {
    Locked,
    Unlocked(Zeroizing<String>),
}

pub struct SyncEvent {
    pub user_id: String,
    pub state: SyncState,
    pub changed_at: u64,
    pub ctx: RequestCtx,
}

#[async_trait::async_trait]
pub trait BiometricsProvider: Send + Sync + 'static {
    /// Must be local and fast (< 20 ms): no network, no UI.
    async fn status(&self, user_id: &str, ctx: RequestCtx) -> BiometricsStatus;
    /// Returns the base64 user key or `None`. Must return within its own TTL (50 s).
    async fn unlock(&self, user_id: &str, ctx: RequestCtx) -> Option<Zeroizing<String>>;
    async fn authenticate(&self, _ctx: RequestCtx) -> bool {
        false
    }
    /// Passive `Sync` from the extension. The provider decides (enrollment window) whether to keep
    /// the key; the bridge never replies to a Sync.
    async fn on_sync(&self, event: SyncEvent);
    /// A host connection went away: cancel its pending requests.
    async fn on_host_disconnected(&self, _host_id: i32) {}
    /// A host connection appeared; `browser` is the verified name of the app behind it.
    async fn on_host_connected(&self, _host_id: i32, _browser: String) {}
}

type Client = IpcClientImpl<NoiseCryptoProvider, HostBackend, InMemorySessionRepository<NoiseCryptoProviderState>>;

pub struct Bridge {
    pub client: Arc<Client>,
    pub backend: HostBackend,
}

fn host_id_of(info: &RpcRequestInfo) -> i32 {
    match &info.source {
        Source::BrowserBackground { id: HostId::Id(n) } => *n,
        _ => -1,
    }
}

struct StatusH(Arc<dyn BiometricsProvider>);
impl RpcHandler for StatusH {
    type Request = GetBiometricsStatusRequest;
    async fn handle(&self, req: Self::Request, info: RpcRequestInfo) -> BiometricsStatus {
        let ctx = RequestCtx { host_id: host_id_of(&info) };
        tokio::time::timeout(STATUS_HARD_CAP, self.0.status(&req.user_id, ctx))
            .await
            .unwrap_or(BiometricsStatus::HardwareUnavailable)
    }
}

struct UnlockH(Arc<dyn BiometricsProvider>);
impl RpcHandler for UnlockH {
    type Request = UnlockBiometricsRequest;
    async fn handle(&self, req: Self::Request, info: RpcRequestInfo) -> UnlockBiometricsResponse {
        let ctx = RequestCtx { host_id: host_id_of(&info) };
        let key = tokio::time::timeout(UNLOCK_HARD_CAP, self.0.unlock(&req.user_id, ctx)).await.ok().flatten();
        UnlockBiometricsResponse { user_key: key }
    }
}

struct AuthH(Arc<dyn BiometricsProvider>);
impl RpcHandler for AuthH {
    type Request = AuthenticateBiometricsRequest;
    async fn handle(&self, _req: Self::Request, info: RpcRequestInfo) -> bool {
        let ctx = RequestCtx { host_id: host_id_of(&info) };
        tokio::time::timeout(UNLOCK_HARD_CAP, self.0.authenticate(ctx)).await.unwrap_or(false)
    }
}

impl Bridge {
    /// Start the IPC client (responder side of Noise NN) and register the handlers.
    pub async fn start(
        backend: HostBackend,
        provider: Arc<dyn BiometricsProvider>,
        version: String,
    ) -> Result<Self, String> {
        let sessions: InMemorySessionRepository<NoiseCryptoProviderState> = RwLock::new(HashMap::new());
        let client = Arc::new(IpcClientImpl::new(NoiseCryptoProvider::new(), backend.clone(), sessions));
        client.register_rpc_handler(DiscoverHandler::new(DiscoverResponse { version })).await;
        client.register_rpc_handler(StatusH(provider.clone())).await;
        client.register_rpc_handler(UnlockH(provider.clone())).await;
        client.register_rpc_handler(AuthH(provider.clone())).await;
        client.start(None).await.map_err(|e| e.to_string())?;

        // Passive shared-unlock receiver. We never answer.
        let mut sub = client.subscribe_typed::<SharedUnlockSync>().await.map_err(|e| e.to_string())?;
        let p = provider.clone();
        tokio::spawn(async move {
            loop {
                match sub.receive(None).await {
                    Ok(msg) => {
                        let ctx = RequestCtx { host_id: host_id_of_source(&msg.source) };
                        let s = msg.payload;
                        let state = match s.state.lock_state {
                            LockState::Locked => SyncState::Locked,
                            LockState::Unlocked { user_key } => SyncState::Unlocked(user_key),
                        };
                        p.on_sync(SyncEvent { user_id: s.user_id, state, changed_at: s.state.changed_at, ctx }).await;
                    }
                    Err(e) => {
                        tracing::debug!(error = ?e, "shared-unlock subscription error");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
        });
        Ok(Self { client, backend })
    }
}

fn host_id_of_source(s: &Source) -> i32 {
    match s {
        Source::BrowserBackground { id: HostId::Id(n) } => *n,
        _ => -1,
    }
}
