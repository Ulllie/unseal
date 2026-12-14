use crate::ProtoError;

/// Maximum Noise frame size (u16 length prefix).
pub const MAX_FRAME: usize = 65_535;

/// `u16be(len) || payload`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn frame_encode(payload: Vec<u8>) -> Result<Vec<u8>, ProtoError> {
    if payload.len() > MAX_FRAME {
        return Err(ProtoError::FrameTooLarge);
    }
    let mut out = Vec::with_capacity(2 + payload.len());
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decode one frame from the start of `buf`. Returns `(payload, consumed)`; empty payload and
/// consumed = 0 means "need more bytes". For streaming use `FrameDecoder`.
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FrameResult {
    pub payload: Vec<u8>,
    pub consumed: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn frame_decode_one(buf: Vec<u8>) -> FrameResult {
    if buf.len() < 2 {
        return FrameResult { payload: vec![], consumed: 0 };
    }
    let len = u16::from_be_bytes([buf[0], buf[1]]) as usize;
    if buf.len() < 2 + len {
        return FrameResult { payload: vec![], consumed: 0 };
    }
    FrameResult { payload: buf[2..2 + len].to_vec(), consumed: (2 + len) as u32 }
}

/// Streaming decoder: `push` bytes as they arrive from TCP, `next_frame` until `None`.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct FrameDecoder {
    buf: std::sync::Mutex<Vec<u8>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl FrameDecoder {
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new() -> Self {
        Self { buf: std::sync::Mutex::new(Vec::new()) }
    }
    pub fn push(&self, bytes: Vec<u8>) {
        self.buf.lock().unwrap().extend_from_slice(&bytes);
    }
    pub fn next_frame(&self) -> Option<Vec<u8>> {
        let mut b = self.buf.lock().unwrap();
        if b.len() < 2 {
            return None;
        }
        let len = u16::from_be_bytes([b[0], b[1]]) as usize;
        if b.len() < 2 + len {
            return None;
        }
        let payload = b[2..2 + len].to_vec();
        b.drain(..2 + len);
        Some(payload)
    }
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Pre-handshake error: ONE unencrypted frame sent instead of the second
/// handshake message, then close. Returns the complete frame including the u16be length prefix.
/// Always < 48 bytes (an IKpsk2 reply is exactly 48), which is how the phone tells them apart.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn encode_prehandshake_error(code: String) -> Result<Vec<u8>, ProtoError> {
    let body = crate::encode_message(crate::Message::Error { code })?;
    if body.len() >= 48 {
        return Err(ProtoError::InvalidArgument("error code too long".into()));
    }
    frame_encode(body)
}

/// `frame` is the frame PAYLOAD (without the length prefix, as `FrameDecoder` yields it).
/// Returns the error code if it is a pre-handshake error frame (payload shorter than 48 bytes and a
/// CBOR `error` message), else `None`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn decode_prehandshake_error(frame: Vec<u8>) -> Option<String> {
    if frame.len() >= 48 {
        return None;
    }
    match crate::decode_message(frame) {
        Ok(crate::Message::Error { code }) => Some(code),
        _ => None,
    }
}
