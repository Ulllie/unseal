//! Unseal phone <-> desktop protocol, sans-IO.
//!
//! No tokio, no OS dependencies. All public types are owned (`Vec<u8>`, `String`),
//! no lifetimes or generics in public functions, so they map cleanly onto UniFFI.

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

mod error;
mod frame;
mod kdf;
mod message;
mod noise;
mod qr;

pub use error::ProtoError;
pub use frame::{decode_prehandshake_error, encode_prehandshake_error, frame_decode_one, frame_encode, FrameDecoder, FrameResult, MAX_FRAME};
pub use kdf::{
    pair_disc_tag, phone_share, random_bytes, sas_from_handshake_hash, session_disc_tag,
    session_disc_tag_matches, session_disc_tag_windows,
};
pub use message::{decode_message, encode_message, Message, PendingRequest};
pub use noise::{generate_static_keypair, public_from_private, NoiseMode, NoiseSession, StaticKeypair};
pub use qr::{qr_decode, qr_encode, qr_is_expired, QrPayload, QR_PREFIX};

/// Protocol version carried in `hello` / `hello_ack`.
pub const PROTO_VERSION: u32 = 1;
/// Prologue strings.
pub const PROLOGUE_PAIR: &[u8] = b"unseal/pair/v1";
pub const PROLOGUE_SESSION: &[u8] = b"unseal/session/v1";
/// Noise pattern.
pub const NOISE_PARAMS: &str = "Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s";
