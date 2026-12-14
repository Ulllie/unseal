use std::sync::Mutex;

use snow::{Builder, HandshakeState, TransportState};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Message, ProtoError, NOISE_PARAMS, PROLOGUE_PAIR, PROLOGUE_SESSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NoiseMode {
    /// prologue `unseal/pair/v1`, psk = psk_qr
    Pair,
    /// prologue `unseal/session/v1`, psk = psk_lt
    Session,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StaticKeypair {
    pub private_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// New X25519 static keypair for Noise.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn generate_static_keypair() -> StaticKeypair {
    let mut sk = [0u8; 32];
    getrandom::getrandom(&mut sk).expect("os rng");
    let secret = StaticSecret::from(sk);
    let public = PublicKey::from(&secret);
    let kp = StaticKeypair { private_key: secret.to_bytes().to_vec(), public_key: public.as_bytes().to_vec() };
    sk.fill(0);
    kp
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn public_from_private(private_key: Vec<u8>) -> Result<Vec<u8>, ProtoError> {
    let arr: [u8; 32] =
        private_key.try_into().map_err(|_| ProtoError::InvalidArgument("private key must be 32 bytes".into()))?;
    Ok(PublicKey::from(&StaticSecret::from(arr)).as_bytes().to_vec())
}

enum Inner {
    Handshake(Box<HandshakeState>),
    Transport(Box<TransportState>),
    /// transient during transition
    Poisoned,
}

struct State {
    inner: Inner,
    initiator: bool,
    hash: Option<Vec<u8>>,
    remote_static: Option<Vec<u8>>,
}

/// A Noise IKpsk2 session (either role). Handshake: initiator `write_handshake` -> responder
/// `read_handshake`, responder `write_handshake` -> initiator `read_handshake`. Afterwards
/// `seal_message` / `open_message` (or raw `encrypt` / `decrypt`).
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct NoiseSession {
    st: Mutex<State>,
}

fn builder<'a>(mode: NoiseMode, local: &'a [u8], psk: &'a [u8]) -> Result<Builder<'a>, ProtoError> {
    let local: &'a [u8; 32] =
        local.try_into().map_err(|_| ProtoError::InvalidArgument("static private key must be 32 bytes".into()))?;
    let psk: &'a [u8; 32] =
        psk.try_into().map_err(|_| ProtoError::InvalidArgument("psk must be 32 bytes".into()))?;
    let params = NOISE_PARAMS.parse().map_err(|e: snow::Error| ProtoError::Noise(e.to_string()))?;
    let prologue = match mode {
        NoiseMode::Pair => PROLOGUE_PAIR,
        NoiseMode::Session => PROLOGUE_SESSION,
    };
    Ok(Builder::new(params).local_private_key(local)?.psk(2, psk)?.prologue(prologue)?)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl NoiseSession {
    /// Phone side. `remote_public` = D_static_pub.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new_initiator(
        mode: NoiseMode,
        local_private: Vec<u8>,
        remote_public: Vec<u8>,
        psk: Vec<u8>,
    ) -> Result<Self, ProtoError> {
        let local = Zeroizing::new(local_private);
        let psk = Zeroizing::new(psk);
        let hs = builder(mode, &local, &psk)?.remote_public_key(&remote_public)?.build_initiator()?;
        Ok(Self::from_hs(hs, true))
    }

    /// Desktop side.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new_responder(mode: NoiseMode, local_private: Vec<u8>, psk: Vec<u8>) -> Result<Self, ProtoError> {
        let local = Zeroizing::new(local_private);
        let psk = Zeroizing::new(psk);
        let hs = builder(mode, &local, &psk)?.build_responder()?;
        Ok(Self::from_hs(hs, false))
    }

    pub fn is_initiator(&self) -> bool {
        self.st.lock().unwrap().initiator
    }

    pub fn is_handshake_finished(&self) -> bool {
        matches!(self.st.lock().unwrap().inner, Inner::Transport(_))
    }

    /// Produce the next handshake message (empty payload).
    pub fn write_handshake(&self) -> Result<Vec<u8>, ProtoError> {
        let mut st = self.st.lock().unwrap();
        let hs = match &mut st.inner {
            Inner::Handshake(h) => h,
            _ => return Err(ProtoError::State("handshake already finished".into())),
        };
        let mut buf = vec![0u8; 512];
        let n = hs.write_message(&[], &mut buf)?;
        buf.truncate(n);
        Self::maybe_finish(&mut st)?;
        Ok(buf)
    }

    /// Consume the peer's handshake message. After the responder's `read_handshake` the initiator's
    /// static key is available through `remote_static_public()`: check it BEFORE `write_handshake`.
    pub fn read_handshake(&self, msg: Vec<u8>) -> Result<(), ProtoError> {
        let mut st = self.st.lock().unwrap();
        let hs = match &mut st.inner {
            Inner::Handshake(h) => h,
            _ => return Err(ProtoError::State("handshake already finished".into())),
        };
        let mut buf = vec![0u8; 512];
        let n = hs.read_message(&msg, &mut buf)?;
        if n != 0 {
            return Err(ProtoError::Noise("unexpected handshake payload".into()));
        }
        Self::maybe_finish(&mut st)?;
        Ok(())
    }

    /// Peer's static public key (responder: available after reading message 1).
    pub fn remote_static_public(&self) -> Option<Vec<u8>> {
        let st = self.st.lock().unwrap();
        if let Some(r) = &st.remote_static {
            return Some(r.clone());
        }
        match &st.inner {
            Inner::Handshake(h) => h.get_remote_static().map(|s| s.to_vec()),
            _ => None,
        }
    }

    /// Handshake transcript hash (only after the handshake finished).
    pub fn handshake_hash(&self) -> Result<Vec<u8>, ProtoError> {
        self.st.lock().unwrap().hash.clone().ok_or_else(|| ProtoError::State("handshake not finished".into()))
    }

    /// 6-digit short authentication string `123 456` (pairing).
    pub fn sas(&self) -> Result<String, ProtoError> {
        Ok(crate::sas_from_handshake_hash(self.handshake_hash()?))
    }

    pub fn encrypt(&self, plaintext: Vec<u8>) -> Result<Vec<u8>, ProtoError> {
        let plaintext = Zeroizing::new(plaintext);
        let mut st = self.st.lock().unwrap();
        match &mut st.inner {
            Inner::Transport(t) => {
                if plaintext.len() + 16 > crate::MAX_FRAME {
                    return Err(ProtoError::FrameTooLarge);
                }
                let mut out = vec![0u8; plaintext.len() + 16];
                let n = t.write_message(&plaintext, &mut out)?;
                out.truncate(n);
                Ok(out)
            }
            _ => Err(ProtoError::State("handshake not finished".into())),
        }
    }

    pub fn decrypt(&self, ciphertext: Vec<u8>) -> Result<Vec<u8>, ProtoError> {
        let mut st = self.st.lock().unwrap();
        match &mut st.inner {
            Inner::Transport(t) => {
                let mut out = vec![0u8; ciphertext.len()];
                let n = t.read_message(&ciphertext, &mut out)?;
                out.truncate(n);
                Ok(out)
            }
            _ => Err(ProtoError::State("handshake not finished".into())),
        }
    }

    /// CBOR-encode and encrypt one message into one Noise transport frame payload.
    pub fn seal_message(&self, msg: Message) -> Result<Vec<u8>, ProtoError> {
        self.encrypt(crate::encode_message(msg)?)
    }

    pub fn open_message(&self, ciphertext: Vec<u8>) -> Result<Message, ProtoError> {
        crate::decode_message(self.decrypt(ciphertext)?)
    }
}

impl NoiseSession {
    fn from_hs(hs: HandshakeState, initiator: bool) -> Self {
        Self {
            st: Mutex::new(State { inner: Inner::Handshake(Box::new(hs)), initiator, hash: None, remote_static: None }),
        }
    }

    fn maybe_finish(st: &mut State) -> Result<(), ProtoError> {
        let done = matches!(&st.inner, Inner::Handshake(h) if h.is_handshake_finished());
        if done {
            if let Inner::Handshake(h) = std::mem::replace(&mut st.inner, Inner::Poisoned) {
                st.hash = Some(h.get_handshake_hash().to_vec());
                st.remote_static = h.get_remote_static().map(|s| s.to_vec());
                st.inner = Inner::Transport(Box::new(h.into_transport_mode()?));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packets shorter than the authentication tag used to panic inside `snow` before 0.10.3.
    #[test]
    fn short_packets_are_an_error() {
        let (p, d) = (generate_static_keypair(), generate_static_keypair());
        let a = NoiseSession::new_initiator(NoiseMode::Session, p.private_key, d.public_key, vec![1; 32]).unwrap();
        let b = NoiseSession::new_responder(NoiseMode::Session, d.private_key, vec![1; 32]).unwrap();
        for n in [0, 1, 15, 40] {
            assert!(NoiseSession::new_responder(NoiseMode::Session, vec![2; 32], vec![1; 32]).unwrap().read_handshake(vec![0; n]).is_err());
        }
        b.read_handshake(a.write_handshake().unwrap()).unwrap();
        a.read_handshake(b.write_handshake().unwrap()).unwrap();
        for n in [0, 1, 15, 16, 17] {
            assert!(b.open_message(vec![0; n]).is_err());
        }
        assert_eq!(b.open_message(a.seal_message(Message::Unpair).unwrap()).unwrap(), Message::Unpair);
    }
}
