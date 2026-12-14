#[derive(Debug, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error), uniffi(flat_error))]
pub enum ProtoError {
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("noise: {0}")]
    Noise(String),
    #[error("wrong state: {0}")]
    State(String),
    #[error("cbor: {0}")]
    Cbor(String),
    #[error("unknown message type: {0}")]
    UnknownMessage(String),
    #[error("invalid qr: {0}")]
    Qr(String),
    #[error("frame too large")]
    FrameTooLarge,
}

impl From<snow::Error> for ProtoError {
    fn from(e: snow::Error) -> Self {
        ProtoError::Noise(e.to_string())
    }
}
