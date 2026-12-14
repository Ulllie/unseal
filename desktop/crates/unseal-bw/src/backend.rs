//! `CommunicationBackend` for the agent: destination `BrowserBackground{Id(n)}` is nm-host connection n.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use bitwarden_ipc::{
    CommunicationBackend, CommunicationBackendReceiver, Endpoint, ErrorKind, HostId, IncomingMessage,
    IpcErrorKind, OutgoingMessage, Source,
};
use tokio::sync::{broadcast, mpsc};

use crate::wire;

/// One Noise message. Everything an extension says to the desktop is far smaller, and the SDK expects
/// that a decrypted message fits into a buffer of this size.
const MAX_PAYLOAD: usize = 65_535;

#[derive(Debug)]
pub enum BackendError {
    Unreachable,
    Closed,
}
impl IpcErrorKind for BackendError {
    fn kind(&self) -> ErrorKind {
        match self {
            BackendError::Unreachable => ErrorKind::Unreachable,
            BackendError::Closed => ErrorKind::Fatal,
        }
    }
}

struct Inner {
    hosts: Mutex<HashMap<i32, mpsc::UnboundedSender<String>>>,
    incoming: broadcast::Sender<IncomingMessage>,
}

#[derive(Clone)]
pub struct HostBackend {
    inner: Arc<Inner>,
}

impl Default for HostBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl HostBackend {
    pub fn new() -> Self {
        let (tx, _rx) = broadcast::channel(64);
        Self { inner: Arc::new(Inner { hosts: Mutex::new(HashMap::new()), incoming: tx }) }
    }

    /// Register a host connection; returns the channel of JSON strings to write to that host's stdout.
    pub fn register_host(&self, id: i32) -> mpsc::UnboundedReceiver<String> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.inner.hosts.lock().unwrap().insert(id, tx);
        rx
    }

    pub fn unregister_host(&self, id: i32) {
        self.inner.hosts.lock().unwrap().remove(&id);
    }

    pub fn connected_hosts(&self) -> Vec<i32> {
        self.inner.hosts.lock().unwrap().keys().copied().collect()
    }

    /// Feed a JSON text received from host `id` (browser -> agent). Non-IPC and non-`DesktopRenderer`
    /// messages are dropped.
    pub fn deliver_from_host(&self, id: i32, json: &str) {
        let env = match wire::parse(json) {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "malformed native message dropped");
                return;
            }
        };
        if env.kind != wire::TYPE_IPC || env.message.destination != Endpoint::DesktopRenderer {
            return;
        }
        if env.message.payload.len() > MAX_PAYLOAD {
            tracing::warn!(id, bytes = env.message.payload.len(), "oversized message dropped");
            return;
        }
        let _ = self.inner.incoming.send(IncomingMessage {
            payload: env.message.payload,
            destination: Endpoint::DesktopRenderer,
            source: Source::BrowserBackground { id: HostId::Id(id) },
            topic: env.message.topic,
        });
    }
}

pub struct HostReceiver(tokio::sync::Mutex<broadcast::Receiver<IncomingMessage>>);

impl CommunicationBackend for HostBackend {
    type SendError = BackendError;
    type Receiver = HostReceiver;

    async fn send(&self, message: OutgoingMessage) -> Result<(), Self::SendError> {
        let id = match &message.destination {
            Endpoint::BrowserBackground { id: HostId::Id(n) } => *n,
            _ => return Err(BackendError::Unreachable),
        };
        let json = wire::forwarded_message(
            wire::WireMessage { destination: message.destination, payload: message.payload, topic: message.topic },
            Source::DesktopRenderer,
        );
        let tx = self.inner.hosts.lock().unwrap().get(&id).cloned();
        match tx {
            Some(tx) => tx.send(json).map_err(|_| BackendError::Unreachable),
            None => Err(BackendError::Unreachable),
        }
    }

    async fn subscribe(&self) -> Self::Receiver {
        HostReceiver(tokio::sync::Mutex::new(self.inner.incoming.subscribe()))
    }
}

impl CommunicationBackendReceiver for HostReceiver {
    type ReceiveError = BackendError;

    async fn receive(&self) -> Result<IncomingMessage, Self::ReceiveError> {
        let mut rx = self.0.lock().await;
        loop {
            match rx.recv().await {
                Ok(m) => return Ok(m),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return Err(BackendError::Closed),
            }
        }
    }
}
