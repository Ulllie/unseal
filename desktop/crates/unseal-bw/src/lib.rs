//! Bitwarden SDK-IPC adapter.
//!
//! The only crate that depends on `bitwarden-ipc` (pinned git rev). It exposes
//! * `wire`: JSON framing of the Native Messaging payloads (`bitwarden-ipc-message`),
//! * `HostBackend`: a `CommunicationBackend` that talks to nm-host connections,
//! * `Bridge`: IPC client (Noise NN responder via `NoiseCryptoProvider`) with the RPC handlers
//!   `DiscoverRequest`, `GetBiometricsStatus`, `UnlockBiometrics`, `AuthenticateBiometrics`
//!   and a passive `password-manager.shared-unlock.sync` receiver (enrollment).
//!
//! Unseal NEVER sends a `Sync` message.

pub mod backend;
pub mod bridge;
pub mod rpc;
pub mod wire;

pub use backend::HostBackend;
pub use bridge::{Bridge, BiometricsProvider, RequestCtx, SyncEvent, SyncState};
pub use rpc::BiometricsStatus;
