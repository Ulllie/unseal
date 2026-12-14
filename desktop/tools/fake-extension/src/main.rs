//! Fake Bitwarden extension background. Usage:
//!   fake-extension --nm-host <path> [--user-id ID] [--expect-key B64] [--sync-key B64] [--garbage] [--no-unlock] [-- host args...]
//! Spawns the real nm-host with piped stdio (as a browser would) and drives Discover,
//! GetBiometricsStatus (500 ms) and UnlockBiometrics (60 s) through bitwarden-ipc as BrowserBackground.
use std::{collections::HashMap, sync::Arc, time::{Duration, Instant}};

use bitwarden_ipc::{
    discover::DiscoverRequest, CommunicationBackend, CommunicationBackendReceiver, Endpoint, ErrorKind,
    HostId, IncomingMessage, InMemorySessionRepository, IpcClient, IpcClientExt, IpcClientImpl, IpcErrorKind,
    NoiseCryptoProvider, NoiseCryptoProviderState, OutgoingMessage, RpcRequest,
};
use ciborium::Value as Cbor;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::{broadcast, mpsc, Mutex, RwLock},
};
use unseal_bw::wire;
use unseal_bw::rpc::{BiometricsStatus, GetBiometricsStatusRequest, UnlockBiometricsRequest, SYNC_TOPIC};

#[derive(Debug)]
struct ExtErr;
impl IpcErrorKind for ExtErr {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

#[derive(Clone)]
struct ExtBackend {
    to_host: mpsc::UnboundedSender<String>,
    incoming: broadcast::Sender<IncomingMessage>,
}
struct ExtRx(Mutex<broadcast::Receiver<IncomingMessage>>);

impl CommunicationBackend for ExtBackend {
    type SendError = ExtErr;
    type Receiver = ExtRx;
    async fn send(&self, m: OutgoingMessage) -> Result<(), ExtErr> {
        // exactly what DesktopIpcTransport.send does
        let j = wire::ipc_message(wire::WireMessage { destination: m.destination, payload: m.payload, topic: m.topic });
        self.to_host.send(j).map_err(|_| ExtErr)
    }
    async fn subscribe(&self) -> ExtRx {
        ExtRx(Mutex::new(self.incoming.subscribe()))
    }
}
impl CommunicationBackendReceiver for ExtRx {
    type ReceiveError = ExtErr;
    async fn receive(&self) -> Result<IncomingMessage, ExtErr> {
        loop {
            match self.0.lock().await.recv().await {
                Ok(m) => return Ok(m),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return Err(ExtErr),
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SyncOut {
    user_id: String,
    state: SyncState,
}
#[derive(Serialize, Deserialize)]
struct SyncState {
    lock_state: serde_json::Value,
    changed_at: u64,
}

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}
fn flag(name: &str) -> bool {
    std::env::args().any(|x| x == name)
}

async fn spawn_host(path: &str, args: &[String]) -> (Child, mpsc::UnboundedSender<String>, broadcast::Sender<IncomingMessage>, tokio::sync::oneshot::Receiver<Instant>) {
    let mut child = Command::new(path).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().expect("spawn nm-host");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (to_host, mut from_client) = mpsc::unbounded_channel::<String>();
    let (inc_tx, _) = broadcast::channel(64);
    let inc = inc_tx.clone();
    let (conn_tx, conn_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        while let Some(j) = from_client.recv().await {
            let b = j.as_bytes();
            if stdin.write_all(&(b.len() as u32).to_ne_bytes()).await.is_err() || stdin.write_all(b).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let mut conn_tx = Some(conn_tx);
        loop {
            let mut len = [0u8; 4];
            if stdout.read_exact(&mut len).await.is_err() {
                break;
            }
            let mut buf = vec![0u8; u32::from_ne_bytes(len) as usize];
            if stdout.read_exact(&mut buf).await.is_err() {
                break;
            }
            let text = String::from_utf8_lossy(&buf).to_string();
            if text.contains("\"command\":\"connected\"") {
                if let Some(t) = conn_tx.take() {
                    let _ = t.send(Instant::now());
                }
                continue;
            }
            if let Ok(env) = wire::parse(&text) {
                if env.kind == wire::TYPE_FORWARDED || env.kind == wire::TYPE_IPC {
                    let src = env.original_source.unwrap_or(bitwarden_ipc::Source::DesktopMain);
                    let _ = inc.send(IncomingMessage { payload: env.message.payload, destination: env.message.destination, source: src, topic: env.message.topic });
                }
            }
        }
    });
    (child, to_host, inc_tx, conn_rx)
}

#[tokio::main]
async fn main() {
    let host = arg("--nm-host").expect("--nm-host");
    let user_id = arg("--user-id").unwrap_or_else(|| "11111111-2222-3333-4444-555555555555".into());
    let host_args: Vec<String> = std::env::args().skip_while(|a| a != "--").skip(1).collect();
    let started = Instant::now();
    let (_child, to_host, inc, conn_rx) = spawn_host(&host, &host_args).await;

    // 1. connected within 5 s
    let connected_at = match tokio::time::timeout(Duration::from_secs(5), conn_rx).await {
        Ok(Ok(t)) => t,
        _ => fail("host did not send connected within 5 s"),
    };
    println!("[ok] connected after {} ms (limit 5000)", (connected_at - started).as_millis());

    let raw = to_host.clone();
    let backend = ExtBackend { to_host, incoming: inc };
    let sessions: InMemorySessionRepository<NoiseCryptoProviderState> = RwLock::new(HashMap::new());
    let client = Arc::new(IpcClientImpl::new(NoiseCryptoProvider::new(), backend, sessions));
    client.start(None).await.unwrap();

    // 2. Discover within 5 s
    let t = Instant::now();
    let dr = tokio::time::timeout(Duration::from_secs(5), client.request(DiscoverRequest, Endpoint::DesktopRenderer, None)).await;
    match dr {
        Ok(Ok(r)) => println!("[ok] Discover -> version={:?} in {} ms (limit 5000)", r.version, t.elapsed().as_millis()),
        other => fail(&format!("Discover failed: {other:?}")),
    }

    // packets no honest extension sends, inside the established session: the agent has to survive them
    if flag("--garbage") {
        for n in [0usize, 1, 15, 16, 70_000] {
            let mut p = vec![];
            let map = |k: &str, v| (Cbor::Text(k.into()), v);
            let body = Cbor::Map(vec![map("payload", Cbor::Bytes(vec![0; n])), map("nonce", Cbor::Integer(1.into()))]);
            let frame = Cbor::Map(vec![map("TransportFrame", body)]);
            ciborium::into_writer(&frame, &mut p).unwrap();
            raw.send(wire::ipc_message(wire::WireMessage { destination: Endpoint::DesktopRenderer, payload: p, topic: None })).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        println!("[ok] garbage sent");
    }

    // 3. status within 500 ms
    let t = Instant::now();
    let st = tokio::time::timeout(Duration::from_millis(500), client.request(GetBiometricsStatusRequest { user_id: user_id.clone() }, Endpoint::DesktopRenderer, None)).await;
    let st: BiometricsStatus = match st {
        Ok(Ok(s)) => s,
        other => fail(&format!("GetBiometricsStatus failed/timeout: {other:?}")),
    };
    println!("[ok] GetBiometricsStatus -> {:?} in {} ms (limit 500)", st, t.elapsed().as_millis());
    if let Some(want) = arg("--expect-status") {
        if format!("{st:?}") != want {
            fail(&format!("expected status {want}"));
        }
    }

    // optional passive Sync (enrollment test): the real extension sends this to DesktopRenderer
    if let Some(key) = arg("--sync-key") {
        let payload = SyncOut { user_id: user_id.clone(), state: SyncState { lock_state: serde_json::json!({"Unlocked": {"user_key": key}}), changed_at: 1000 } };
        client
            .send(OutgoingMessage { payload: serde_json::to_vec(&payload).unwrap(), destination: Endpoint::DesktopRenderer, topic: Some(SYNC_TOPIC.into()) })
            .await
            .expect("send sync");
        println!("[ok] Sync sent");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    if flag("--no-unlock") {
        return;
    }
    // 4. unlock within 60 s
    let t = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(60), client.request(UnlockBiometricsRequest { user_id: user_id.clone() }, Endpoint::DesktopRenderer, None)).await;
    let key = match r {
        Ok(Ok(resp)) => resp.user_key,
        other => fail(&format!("UnlockBiometrics failed/timeout: {other:?}")),
    };
    let el = t.elapsed();
    println!("[ok] UnlockBiometrics -> {} in {} ms (limit 60000)", if key.is_some() { "user_key present" } else { "user_key null" }, el.as_millis());
    if let Some(expect) = arg("--expect-key") {
        let got = key.as_ref().map(|k| k.as_str().to_string());
        if got.as_deref() != Some(expect.as_str()) {
            fail("user_key mismatch");
        }
        println!("[ok] user_key matches expected");
    }
    if flag("--expect-null") && key.is_some() {
        fail("expected null user_key");
    }
    let _ = HostId::Own;
    let _ = <UnlockBiometricsRequest as RpcRequest>::NAME;
    println!("RESULT: PASS");
}

fn fail(msg: &str) -> ! {
    println!("RESULT: FAIL: {msg}");
    std::process::exit(1)
}
