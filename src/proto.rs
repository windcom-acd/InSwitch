use crate::config::ScreenRect;
use anyhow::{anyhow, bail, Context, Result};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

pub const MAGIC: [u8; 4] = *b"ISW3";
pub const MAX_FRAME: usize = 48 * 1024 * 1024;
const TAG_LEN: usize = 16;
const MAX_PLAIN: usize = MAX_FRAME - TAG_LEN;

pub const DIR_SERVER_TO_CLIENT: u8 = 0;
pub const DIR_CLIENT_TO_SERVER: u8 = 1;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Msg {
    /// Master asks the slave to start accepting virtual input, with the
    /// pointer at this slave position (None: the middle of its main monitor).
    Enter {
        pos: Option<(i32, i32)>,
        /// With no position: put the pointer where it was last.
        resume: bool,
    },
    /// Slave says the pointer crossed back, arriving at this master position
    /// (None: control was released without a pointer transition).
    Leave {
        pos: Option<(i32, i32)>,
    },
    Key {
        vk: u32,
        scan: u32,
        flags: u32,
        down: bool,
    },
    MouseButton {
        button: u8,
        down: bool,
    },
    Wheel {
        delta: i32,
        horizontal: bool,
    },
    /// Relative mouse movement from raw input on the master.
    MouseMoveRel {
        dx: i32,
        dy: i32,
    },
    Clipboard {
        text: Option<String>,
        image: Option<Vec<u8>>,
    },
    ReleaseAll,
    LockAll,
    Ping(u64),
    Pong(u64),
    /// The sender's monitors, in its own desktop coordinates.
    Screens(Vec<ScreenRect>),
    /// Master tells the slave where the two desktops touch.
    Layout {
        master: Vec<ScreenRect>,
        offset: (i32, i32),
    },
    /// Asks the other PC to shut down (it decides how, or ignores it).
    Shutdown {
        from: String,
    },
    /// Master starts or stops mirroring its input to the slave.
    Mirror {
        on: bool,
        /// Map the pointer to the slave's main screen only.
        primary_only: bool,
    },
    /// Mirrored pointer position, 0..=65535 across the slave's screen area.
    MirrorMove {
        x: u16,
        y: u16,
    },
    /// Type these keys (a macro or key binding).
    PlayKeys(Vec<crate::config::MacroKey>),
    /// Lock the receiving PC (the master's lock shortcut).
    Lock,
    /// Ctrl+Alt+Del equivalent: open Task Manager on the receiving PC.
    TaskManager,
    /// The sender copied files; the receiver may download them over the
    /// pairing port.
    FilesOffer {
        offer: u64,
        names: Vec<String>,
        count: u32,
        bytes: u64,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Handshake {
    Client { proof: Vec<u8> },
    ServerOk { proof: Vec<u8> },
}

pub struct CryptoSession {
    send: Crypto,
    recv: Crypto,
}

impl CryptoSession {
    pub fn new(key: [u8; 32], send_direction: u8, recv_direction: u8) -> Self {
        Self {
            send: Crypto::new(key, send_direction),
            recv: Crypto::new(key, recv_direction),
        }
    }

    pub fn write<W: Write>(&mut self, writer: &mut W, msg: &impl Serialize) -> Result<()> {
        write_frame(writer, &mut self.send, msg)
    }

    pub fn read<R: Read, T: for<'de> Deserialize<'de>>(&mut self, reader: &mut R) -> Result<T> {
        read_frame(reader, &mut self.recv)
    }

    pub fn split(self) -> (Crypto, Crypto) {
        (self.send, self.recv)
    }
}

pub struct Crypto {
    cipher: ChaCha20Poly1305,
    direction: u8,
    counter: u64,
}

impl Crypto {
    pub fn new(key: [u8; 32], direction: u8) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new((&key).into()),
            direction,
            counter: 0,
        }
    }

    fn nonce_for(counter: u64, direction: u8) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[0] = direction;
        nonce[4..].copy_from_slice(&counter.to_be_bytes());
        nonce
    }

    pub fn encrypt(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        if plain.len() > MAX_PLAIN {
            bail!("message is too large ({} bytes)", plain.len());
        }
        let nonce_bytes = Self::nonce_for(self.counter, self.direction);
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| anyhow!("nonce counter exhausted"))?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        self.cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plain,
                    aad: &MAGIC,
                },
            )
            .map_err(|_| anyhow!("encryption failed"))
    }

    pub fn decrypt(&mut self, nonce_bytes: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
        if nonce_bytes.len() != 12 {
            bail!("bad nonce length");
        }
        // Enforce the monotonically increasing counter for this direction.
        let expected = Self::nonce_for(self.counter, self.direction);
        if nonce_bytes != expected {
            bail!("unexpected nonce/counter");
        }
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| anyhow!("nonce counter exhausted"))?;
        let nonce = Nonce::from_slice(nonce_bytes);
        self.cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad: &MAGIC,
                },
            )
            .map_err(|_| anyhow!("decryption failed (wrong pairing code?)"))
    }
}

pub fn write_frame<W: Write>(
    writer: &mut W,
    crypto: &mut Crypto,
    msg: &impl Serialize,
) -> Result<()> {
    let plain = bincode::serialize(msg).context("serialising message")?;
    let nonce = Crypto::nonce_for(crypto.counter, crypto.direction);
    let ciphertext = crypto.encrypt(&plain)?;
    let len = u32::try_from(ciphertext.len()).context("frame too large")?;
    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(&nonce)?;
    writer.write_all(&ciphertext)?;
    writer.flush()?;
    Ok(())
}

pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(
    reader: &mut R,
    crypto: &mut Crypto,
) -> Result<T> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if !(TAG_LEN..=MAX_FRAME).contains(&len) {
        bail!("invalid frame length {len}");
    }
    let mut nonce = [0u8; 12];
    reader.read_exact(&mut nonce)?;
    let mut ciphertext = vec![0u8; len];
    reader.read_exact(&mut ciphertext)?;
    let plain = crypto.decrypt(&nonce, &ciphertext)?;
    bincode::deserialize(&plain).context("decoding message")
}

pub fn random_salt() -> [u8; 16] {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    salt
}

pub fn random_challenge() -> [u8; 32] {
    let mut challenge = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut challenge);
    challenge
}

pub fn derive_key(salt: &[u8], code: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"InputSwitch pairing key v1");
    hasher.update((salt.len() as u32).to_be_bytes());
    hasher.update(salt);
    hasher.update((code.len() as u32).to_be_bytes());
    hasher.update(code.as_bytes());
    hasher.finalize().into()
}

fn make_proof(key: &[u8; 32], label: &[u8], challenge: &[u8]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(b"InputSwitch auth v1");
    mac.update(label);
    mac.update(challenge);
    mac.finalize().into_bytes().into()
}

pub fn client_proof(key: &[u8; 32], challenge: &[u8]) -> [u8; 32] {
    make_proof(key, b"client", challenge)
}

pub fn server_proof(key: &[u8; 32], challenge: &[u8]) -> [u8; 32] {
    make_proof(key, b"server", challenge)
}

pub fn verify_proof(expected: &[u8; 32], got: &[u8]) -> bool {
    if got.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in expected.iter().zip(got.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_roundtrip_and_counter() {
        let key = derive_key(b"0123456789abcdef", "ABCD1234");
        let mut a = Crypto::new(key, DIR_SERVER_TO_CLIENT);
        let mut b = Crypto::new(key, DIR_SERVER_TO_CLIENT);

        let mut frame = Vec::new();
        write_frame(&mut frame, &mut a, &Msg::Ping(42)).unwrap();
        let msg: Msg = read_frame(&mut frame.as_slice(), &mut b).unwrap();
        assert!(matches!(msg, Msg::Ping(42)));

        // The same bytes cannot be replayed because the counter must advance.
        let replay: Result<Msg> = read_frame(&mut frame.as_slice(), &mut b);
        assert!(replay.is_err());
    }

    #[test]
    fn wrong_code_fails() {
        let good = derive_key(b"0123456789abcdef", "ABCD1234");
        let bad = derive_key(b"0123456789abcdef", "ABCD1235");
        let mut a = Crypto::new(good, DIR_CLIENT_TO_SERVER);
        let mut b = Crypto::new(bad, DIR_CLIENT_TO_SERVER);
        let mut frame = Vec::new();
        write_frame(&mut frame, &mut a, &Msg::Pong(1)).unwrap();
        assert!(read_frame::<_, Msg>(&mut frame.as_slice(), &mut b).is_err());
    }

    #[test]
    fn proof_checks() {
        let key = derive_key(b"salt", "123456");
        let p = client_proof(&key, b"challenge");
        assert!(verify_proof(&p, &p));
        assert!(!verify_proof(&p, b"short"));
    }
}
