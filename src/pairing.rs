//! One-click pairing between two PCs found by discovery.
//!
//! 1. The PC where the user clicks "Connect" (the initiator) opens a TCP
//!    connection to the other PC's pairing port and sends its X25519 public
//!    key, its name and which PC will be the master.
//! 2. The other PC answers at once with its own public key, then asks its
//!    user to accept. Both screens show the same six digits, derived from
//!    both public keys, so the user can check nobody is in the middle.
//! 3. On accept, both sides compute the same shared key and store it as the
//!    paired peer. Sessions then use that key instead of a typed code.

use crate::config::{Edge, PairedPeer, Role};
use crate::discovery::{NearbyPeer, PAIR_PORT};
use crate::state::{AppCmd, Shared};
use anyhow::{bail, Context, Result};
use crossbeam_channel::{bounded, Sender};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use x25519_dalek::{EphemeralSecret, PublicKey};

const MAGIC: [u8; 4] = *b"ISWP";
const VERSION: u8 = 1;
/// How long the other PC's user has to accept.
const DECISION_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MSG: usize = 8 * 1024;

#[derive(Serialize, Deserialize, Debug)]
enum PairMsg {
    Request {
        magic: [u8; 4],
        version: u8,
        id: String,
        name: String,
        public: [u8; 32],
        /// True when the initiator will control the other PC.
        initiator_is_master: bool,
        /// Edge of the master's monitor that leads to the slave.
        master_edge: Edge,
        port: u16,
    },
    Hello {
        id: String,
        name: String,
        public: [u8; 32],
        port: u16,
    },
    Accept,
    Reject {
        reason: String,
    },
}

/// A pairing request waiting for this PC's user.
pub struct IncomingPair {
    pub name: String,
    pub ip: IpAddr,
    pub verify: String,
    /// True when the other PC will control this one.
    pub other_is_master: bool,
    decision: Sender<bool>,
}

impl IncomingPair {
    pub fn answer(&self, accept: bool) {
        let _ = self.decision.try_send(accept);
    }
}

/// Progress of a pairing this PC started.
#[derive(Clone)]
pub enum Outgoing {
    Connecting {
        name: String,
    },
    Waiting {
        name: String,
        verify: String,
    },
    Done {
        name: String,
        ok: bool,
        message: String,
    },
}

#[derive(Default)]
pub struct PairingState {
    pub incoming: Option<IncomingPair>,
    pub outgoing: Option<Outgoing>,
}

fn write_msg(stream: &mut TcpStream, msg: &PairMsg) -> Result<()> {
    let bytes = bincode::serialize(msg)?;
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

fn read_msg(stream: &mut TcpStream) -> Result<PairMsg> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_MSG {
        bail!("invalid pairing message length {len}");
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(bincode::deserialize(&buf)?)
}

fn sorted(a: &[u8; 32], b: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    if a <= b {
        (*a, *b)
    } else {
        (*b, *a)
    }
}

/// Six digits both PCs show for the same pair of public keys.
pub fn verify_code(a: &[u8; 32], b: &[u8; 32]) -> String {
    let (lo, hi) = sorted(a, b);
    let mut h = Sha256::new();
    h.update(b"InputSwitch verify v1");
    h.update(lo);
    h.update(hi);
    let digest = h.finalize();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn derive_key(shared_secret: &[u8; 32], a: &[u8; 32], b: &[u8; 32]) -> String {
    let (lo, hi) = sorted(a, b);
    let mut h = Sha256::new();
    h.update(b"InputSwitch pairing v1");
    h.update(shared_secret);
    h.update(lo);
    h.update(hi);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn agree(secret: EphemeralSecret, mine: &[u8; 32], theirs: &[u8; 32]) -> Result<String> {
    let shared = secret.diffie_hellman(&PublicKey::from(*theirs));
    if !shared.was_contributory() {
        bail!("the other PC sent an invalid key");
    }
    Ok(derive_key(shared.as_bytes(), mine, theirs))
}

fn new_keypair() -> (EphemeralSecret, [u8; 32]) {
    let secret = EphemeralSecret::random_from_rng(rand::rngs::OsRng);
    let public = PublicKey::from(&secret).to_bytes();
    (secret, public)
}

/// Stores the new pairing, takes the agreed role and reconnects.
fn apply(shared: &Shared, peer: PairedPeer, i_am_master: bool, master_edge: Edge) {
    let mut cfg = shared.config.read().unwrap().clone();
    let name = peer.name.clone();
    let previous_id = cfg.paired.as_ref().map(|p| p.id.clone());
    cfg.paired = Some(peer);
    cfg.role = if i_am_master {
        Role::Master
    } else {
        Role::Slave
    };
    cfg.edge = master_edge;
    // A new pairing starts from the side picked in the dialog.
    if cfg.paired.as_ref().map(|p| p.id.as_str()) != previous_id.as_deref() {
        cfg.peer_screens.clear();
    }
    cfg.layout_offset = None;
    if let Err(err) = cfg.save(&shared.config_path) {
        shared.log(format!("Could not save the pairing: {err:#}"));
    }
    *shared.config.write().unwrap() = cfg.clone();
    crate::input::apply_config(&cfg);
    shared.enabled.store(true, Ordering::SeqCst);
    shared.config_gen.fetch_add(1, Ordering::SeqCst);
    let _ = shared.cmd_tx.send(AppCmd::Reload);
    shared.log(format!(
        "Paired with {name}; this PC is now the {}",
        cfg.role
    ));
}

// ---------------------------------------------------------------------------
// Answering side
// ---------------------------------------------------------------------------

pub fn start_server(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let listener = match TcpListener::bind(("0.0.0.0", PAIR_PORT)) {
            Ok(listener) => listener,
            Err(err) => {
                shared.log(format!(
                    "Pairing: port {PAIR_PORT} is busy ({err}); other PCs cannot pair with this one"
                ));
                return;
            }
        };
        for stream in listener.incoming() {
            if shared.exit.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            if is_file_request(&stream) {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let ip = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
                    if let Err(err) = crate::files::serve(&shared, stream) {
                        shared.log(format!("File copy to {ip} failed: {err:#}"));
                    }
                });
                continue;
            }
            let ip = stream
                .peer_addr()
                .map(|a| a.ip())
                .unwrap_or(IpAddr::from([0, 0, 0, 0]));
            if let Err(err) = answer(&shared, &mut stream, ip) {
                shared.log(format!("Pairing request from {ip} failed: {err:#}"));
            }
            shared.pairing.lock().unwrap().incoming = None;
        }
    });
}

/// A file download starts with crate::files::MAGIC instead of a pairing
/// message. Consumes the magic when it is there.
fn is_file_request(stream: &TcpStream) -> bool {
    use std::io::Read;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut head = [0u8; 4];
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match stream.peek(&mut head) {
            Ok(4) => break,
            Ok(0) | Err(_) => return false,
            Ok(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Ok(_) => return false,
        }
    }
    if head != crate::files::MAGIC {
        return false;
    }
    let mut reader: &TcpStream = stream;
    reader.read_exact(&mut head).is_ok()
}

fn answer(shared: &Shared, stream: &mut TcpStream, ip: IpAddr) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let PairMsg::Request {
        magic,
        version,
        id,
        name,
        public: theirs,
        initiator_is_master,
        master_edge,
        port,
    } = read_msg(stream)?
    else {
        bail!("unexpected message");
    };
    if magic != MAGIC || version != VERSION {
        bail!("incompatible InSwitch version");
    }
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let id: String = id.chars().take(64).collect();
    if !shared.config.read().unwrap().allows(ip, Some(&name)) {
        let _ = write_msg(
            stream,
            &PairMsg::Reject {
                reason: "this PC's Access control does not allow connections from your PC".into(),
            },
        );
        bail!("refused {name}: not allowed by Access control");
    }

    let (secret, mine) = new_keypair();
    let (my_id, my_name, my_port) = {
        let cfg = shared.config.read().unwrap();
        (cfg.device_id.clone(), cfg.display_name(), cfg.listen_port)
    };
    write_msg(
        stream,
        &PairMsg::Hello {
            id: my_id,
            name: my_name,
            public: mine,
            port: my_port,
        },
    )?;

    let verify = verify_code(&mine, &theirs);
    let (tx, rx) = bounded::<bool>(1);
    {
        let mut state = shared.pairing.lock().unwrap();
        if state.incoming.is_some() {
            drop(state);
            let _ = write_msg(
                stream,
                &PairMsg::Reject {
                    reason: "another pairing request is open".into(),
                },
            );
            bail!("busy with another request");
        }
        state.incoming = Some(IncomingPair {
            name: name.clone(),
            ip,
            verify,
            other_is_master: initiator_is_master,
            decision: tx,
        });
    }
    shared.log(format!("{name} ({ip}) wants to pair with this PC"));
    crate::ui::show();

    let accepted = rx.recv_timeout(DECISION_TIMEOUT).unwrap_or(false);
    shared.pairing.lock().unwrap().incoming = None;
    if !accepted {
        let _ = write_msg(
            stream,
            &PairMsg::Reject {
                reason: "the request was declined".into(),
            },
        );
        shared.log(format!("Declined pairing with {name}"));
        return Ok(());
    }

    let key = agree(secret, &mine, &theirs)?;
    write_msg(stream, &PairMsg::Accept)?;
    apply(
        shared,
        PairedPeer {
            id,
            name,
            key,
            address: SocketAddr::new(ip, port).to_string(),
        },
        !initiator_is_master,
        master_edge,
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Initiating side
// ---------------------------------------------------------------------------

/// Starts pairing with `target` in the background. Progress is published in
/// `shared.pairing.outgoing`. `side` is where the target PC stands relative
/// to this one.
pub fn connect(shared: Arc<Shared>, target: NearbyPeer, i_am_master: bool, side: Edge) {
    shared.pairing.lock().unwrap().outgoing = Some(Outgoing::Connecting {
        name: target.name.clone(),
    });
    std::thread::spawn(move || {
        let name = target.name.clone();
        let result = initiate(&shared, &target, i_am_master, side);
        let done = match result {
            Ok(()) => Outgoing::Done {
                name: name.clone(),
                ok: true,
                message: format!("Paired with {name}."),
            },
            Err(err) => {
                shared.log(format!("Pairing with {name} failed: {err:#}"));
                Outgoing::Done {
                    name: name.clone(),
                    ok: false,
                    message: format!("{err:#}"),
                }
            }
        };
        shared.pairing.lock().unwrap().outgoing = Some(done);
    });
}

fn initiate(shared: &Shared, target: &NearbyPeer, i_am_master: bool, side: Edge) -> Result<()> {
    // The master's edge leading to the slave. If the target is to the right of
    // this PC and the target is the master, this PC is on the target's left.
    let master_edge = if i_am_master { side } else { side.opposite() };
    if !shared
        .config
        .read()
        .unwrap()
        .allows(target.ip, Some(&target.name))
    {
        bail!(
            "{} is not allowed by this PC's Access control. Change it on the Security page.",
            target.name
        );
    }
    let addr = SocketAddr::new(target.ip, target.pair_port);
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .with_context(|| format!("could not reach {} at {}", target.name, target.ip))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let (secret, mine) = new_keypair();
    let (my_id, my_name, my_port) = {
        let cfg = shared.config.read().unwrap();
        (cfg.device_id.clone(), cfg.display_name(), cfg.listen_port)
    };
    write_msg(
        &mut stream,
        &PairMsg::Request {
            magic: MAGIC,
            version: VERSION,
            id: my_id,
            name: my_name,
            public: mine,
            initiator_is_master: i_am_master,
            master_edge,
            port: my_port,
        },
    )?;
    let PairMsg::Hello {
        id,
        name,
        public: theirs,
        port,
    } = read_msg(&mut stream).context("no answer from the other PC")?
    else {
        bail!("unexpected answer from the other PC");
    };
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    shared.pairing.lock().unwrap().outgoing = Some(Outgoing::Waiting {
        name: name.clone(),
        verify: verify_code(&mine, &theirs),
    });

    stream.set_read_timeout(Some(DECISION_TIMEOUT + Duration::from_secs(5)))?;
    match read_msg(&mut stream).context("the other PC did not answer in time")? {
        PairMsg::Accept => {}
        PairMsg::Reject { reason } => bail!("{name} did not accept: {reason}"),
        _ => bail!("unexpected answer from the other PC"),
    }
    let key = agree(secret, &mine, &theirs)?;
    apply(
        shared,
        PairedPeer {
            id: id.chars().take(64).collect(),
            name,
            key,
            address: SocketAddr::new(target.ip, port).to_string(),
        },
        i_am_master,
        master_edge,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree_on_key_and_digits() {
        let (a_secret, a_pub) = new_keypair();
        let (b_secret, b_pub) = new_keypair();
        assert_eq!(verify_code(&a_pub, &b_pub), verify_code(&b_pub, &a_pub));
        assert_eq!(verify_code(&a_pub, &b_pub).len(), 7);
        let ka = agree(a_secret, &a_pub, &b_pub).unwrap();
        let kb = agree(b_secret, &b_pub, &a_pub).unwrap();
        assert_eq!(ka, kb);
        assert_eq!(ka.len(), 64);
    }

    #[test]
    fn low_order_key_is_rejected() {
        let (secret, mine) = new_keypair();
        assert!(agree(secret, &mine, &[0u8; 32]).is_err());
    }

    #[test]
    fn messages_roundtrip_over_tcp() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            match read_msg(&mut s).unwrap() {
                PairMsg::Reject { reason } => assert_eq!(reason, "no"),
                other => panic!("unexpected {other:?}"),
            }
        });
        let mut c = TcpStream::connect(addr).unwrap();
        write_msg(
            &mut c,
            &PairMsg::Reject {
                reason: "no".into(),
            },
        )
        .unwrap();
        server.join().unwrap();
    }
}
