//! Finds other InSwitch PCs on the local network.
//!
//! Every PC broadcasts a small, unauthenticated beacon on UDP every two
//! seconds: its device id, name, role and ports. Nothing secret is in it; it
//! only lets the user pick a PC by name, and lets a paired slave find its
//! master after the master's IP address changes. Trust comes from pairing.

use crate::config::Role;
use crate::state::Shared;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DISCOVERY_PORT: u16 = 45874;
pub const PAIR_PORT: u16 = 45875;
const MAGIC: [u8; 4] = *b"ISWD";
const VERSION: u8 = 1;
const INTERVAL: Duration = Duration::from_secs(2);
/// A PC that has not announced itself for this long is dropped from the list.
const EXPIRY: Duration = Duration::from_secs(8);

#[derive(Serialize, Deserialize, Debug)]
struct Beacon {
    magic: [u8; 4],
    version: u8,
    id: String,
    name: String,
    role: Role,
    /// TCP port the master listens on for sessions.
    port: u16,
    /// TCP port for pairing requests.
    pair_port: u16,
    /// Device id this PC is paired with, or empty.
    paired_with: String,
    /// True when this beacon answers another one (so it is not answered again).
    reply: bool,
}

#[derive(Clone, Debug)]
pub struct NearbyPeer {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub ip: IpAddr,
    pub port: u16,
    pub pair_port: u16,
    pub paired_with: String,
    pub last_seen: Instant,
}

impl NearbyPeer {
    pub fn session_addr(&self) -> SocketAddr {
        SocketAddr::new(self.ip, self.port)
    }
}

pub fn start(shared: Arc<Shared>) {
    std::thread::spawn(move || run(shared));
}

/// Current session address of the PC with this device id, if it is announcing.
pub fn lookup(shared: &Shared, id: &str) -> Option<SocketAddr> {
    shared
        .nearby
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.session_addr())
}

/// PCs seen recently, sorted by name.
pub fn nearby(shared: &Shared) -> Vec<NearbyPeer> {
    let mut list = shared.nearby.lock().unwrap().clone();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

fn run(shared: Arc<Shared>) {
    let socket = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(socket) => socket,
        Err(err) => {
            shared.log(format!(
                "Discovery: port {DISCOVERY_PORT} is busy ({err}); this PC can announce itself but not see others"
            ));
            match UdpSocket::bind("0.0.0.0:0") {
                Ok(socket) => socket,
                Err(err) => {
                    shared.log(format!("Discovery disabled: {err}"));
                    return;
                }
            }
        }
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));

    let mut last_sent: Option<Instant> = None;
    let mut buf = [0u8; 2048];
    while !shared.exit.load(Ordering::SeqCst) {
        if last_sent.map(|t| t.elapsed() >= INTERVAL).unwrap_or(true) {
            let beacon = own_beacon(&shared, false);
            for target in broadcast_targets() {
                let _ = socket.send_to(&beacon, target);
            }
            last_sent = Some(Instant::now());
            shared
                .nearby
                .lock()
                .unwrap()
                .retain(|p| p.last_seen.elapsed() < EXPIRY);
        }

        let Ok((len, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let Ok(beacon) = bincode::deserialize::<Beacon>(&buf[..len]) else {
            continue;
        };
        if beacon.magic != MAGIC || beacon.version != VERSION {
            continue;
        }
        let own_id = shared.config.read().unwrap().device_id.clone();
        if beacon.id == own_id || beacon.id.is_empty() {
            continue;
        }
        let peer = NearbyPeer {
            id: beacon.id.chars().take(64).collect(),
            name: clean_name(&beacon.name),
            role: beacon.role,
            ip: from.ip(),
            port: beacon.port,
            pair_port: beacon.pair_port,
            paired_with: beacon.paired_with.chars().take(64).collect(),
            last_seen: Instant::now(),
        };
        let is_new = {
            let mut list = shared.nearby.lock().unwrap();
            match list.iter_mut().find(|p| p.id == peer.id) {
                Some(existing) => {
                    *existing = peer;
                    false
                }
                None => {
                    if list.len() < 64 {
                        list.push(peer);
                    }
                    true
                }
            }
        };
        // Answer a newcomer directly so both lists fill in at once.
        if is_new && !beacon.reply {
            let _ = socket.send_to(&own_beacon(&shared, true), from);
        }
    }
}

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    if name.trim().is_empty() {
        "Unnamed PC".into()
    } else {
        name.trim().to_string()
    }
}

fn own_beacon(shared: &Shared, reply: bool) -> Vec<u8> {
    let cfg = shared.config.read().unwrap();
    let beacon = Beacon {
        magic: MAGIC,
        version: VERSION,
        id: cfg.device_id.clone(),
        name: cfg.display_name(),
        role: cfg.role,
        port: cfg.listen_port,
        pair_port: PAIR_PORT,
        paired_with: cfg
            .paired
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default(),
        reply,
    };
    bincode::serialize(&beacon).unwrap_or_default()
}

/// The limited broadcast address plus a /24 broadcast for every local IPv4
/// address, because Windows sends 255.255.255.255 out of one adapter only.
fn broadcast_targets() -> Vec<SocketAddr> {
    let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT))];
    for ip in local_ipv4() {
        let o = ip.octets();
        let bcast = SocketAddr::from((Ipv4Addr::new(o[0], o[1], o[2], 255), DISCOVERY_PORT));
        if !targets.contains(&bcast) {
            targets.push(bcast);
        }
    }
    targets
}

/// This PC's LAN IPv4 addresses.
pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    // Connecting a UDP socket sends nothing; it picks the default interface.
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(SocketAddr::V4(addr)) = socket.local_addr() {
                out.push(*addr.ip());
            }
        }
    }
    // Resolving our own host name lists the addresses of every adapter.
    if let Ok(addrs) = (crate::config::computer_name().as_str(), 0).to_socket_addrs() {
        for addr in addrs {
            if let SocketAddr::V4(v4) = addr {
                out.push(*v4.ip());
            }
        }
    }
    out.retain(|ip| !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified());
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beacon_roundtrip() {
        let beacon = Beacon {
            magic: MAGIC,
            version: VERSION,
            id: "abc".into(),
            name: "OFFICE-PC".into(),
            role: Role::Slave,
            port: 45873,
            pair_port: PAIR_PORT,
            paired_with: String::new(),
            reply: false,
        };
        let bytes = bincode::serialize(&beacon).unwrap();
        assert!(bytes.len() < 256);
        let back: Beacon = bincode::deserialize(&bytes).unwrap();
        assert_eq!(back.name, "OFFICE-PC");
        assert_eq!(back.role, Role::Slave);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  "), "Unnamed PC");
        assert_eq!(clean_name("PC\u{7}1"), "PC1");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 40);
    }
}
