use crate::config::{Config, Role};
use crate::input;
use crate::proto::{
    self, client_proof, derive_key, random_challenge, random_salt, server_proof, verify_proof,
    CryptoSession, Handshake, Msg, DIR_CLIENT_TO_SERVER, DIR_SERVER_TO_CLIENT,
};
use crate::state::{AppCmd, Shared};
use anyhow::{bail, Context, Result};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const HEARTBEAT: Duration = Duration::from_secs(2);
const PEER_TIMEOUT: Duration = Duration::from_secs(9);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(8);
const RETRY_DELAY: Duration = Duration::from_secs(1);
/// A rejected handshake means the code is wrong or the master is busy. Retrying
/// more slowly keeps the log readable and avoids hammering the peer.
const PAIRING_RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct NetHandle {
    inner: Mutex<Option<(u64, Sender<Msg>)>>,
    next_id: AtomicU64,
}

impl NetHandle {
    pub fn install(&self, tx: Sender<Msg>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        *self.inner.lock().unwrap() = Some((id, tx));
        id
    }

    pub fn clear(&self, id: u64) {
        let mut guard = self.inner.lock().unwrap();
        if guard.as_ref().map(|(current, _)| *current) == Some(id) {
            *guard = None;
        }
    }

    /// Drops whatever sender is installed, whichever session it belongs to.
    pub fn clear_all(&self) {
        *self.inner.lock().unwrap() = None;
    }

    pub fn send(&self, msg: Msg) -> bool {
        let guard = self.inner.lock().unwrap();
        if let Some((_, tx)) = guard.as_ref() {
            tx.try_send(msg).is_ok()
        } else {
            false
        }
    }
}

enum Control {
    Continue,
    Reconnect,
    Exit,
}

pub fn supervisor(shared: Arc<Shared>, rx: Receiver<AppCmd>) {
    shared.log("Network supervisor started");
    // Input from the master is injected on this thread.
    crate::platform::boost_current_thread(false);
    let mut last_error = String::new();
    loop {
        if shared.exit.load(Ordering::SeqCst) {
            break;
        }
        if !shared.enabled.load(Ordering::SeqCst) {
            if pause(&shared, &rx) {
                break;
            }
            continue;
        }

        let cfg = shared.config.read().unwrap().clone();
        let result = match cfg.role {
            Role::Master => server_loop(&shared, &rx, &cfg),
            Role::Slave => client_loop(&shared, &rx, &cfg),
        };

        shared.net.clear_all();
        shared.set_connected(false, "", "Disconnected");
        input::set_connected(false);
        input::connection_lost(&shared);

        if let Err(err) = result {
            let text = format!("{err:#}");
            if text != last_error {
                shared.log(format!("Network: {text}"));
                last_error = text;
            }
            shared.set_message(format!("Network error: {err}"));
        } else {
            last_error.clear();
        }

        if shared.exit.load(Ordering::SeqCst) {
            break;
        }
        match wait_command(&shared, &rx, RETRY_DELAY) {
            Control::Exit => break,
            Control::Reconnect | Control::Continue => {}
        }
    }
    shared.net.clear_all();
    shared.set_connected(false, "", "Stopped");
    shared.log("Network supervisor stopped");
}

fn pause(shared: &Shared, rx: &Receiver<AppCmd>) -> bool {
    shared.set_connected(false, "", "Paused by user");
    loop {
        if shared.exit.load(Ordering::SeqCst) {
            return true;
        }
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(AppCmd::Exit) => {
                shared.exit.store(true, Ordering::SeqCst);
                return true;
            }
            Ok(AppCmd::LockAll) => lock_local_and_peer(shared),
            Ok(_) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return true,
        }
        if shared.enabled.load(Ordering::SeqCst) {
            return false;
        }
    }
}

fn wait_command(shared: &Shared, rx: &Receiver<AppCmd>, timeout: Duration) -> Control {
    if shared.exit.load(Ordering::SeqCst) {
        return Control::Exit;
    }
    match rx.recv_timeout(timeout) {
        Ok(cmd) => handle_command(shared, cmd),
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => Control::Continue,
        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => Control::Exit,
    }
}

fn handle_command(shared: &Shared, cmd: AppCmd) -> Control {
    match cmd {
        AppCmd::Reload => Control::Reconnect,
        AppCmd::Reconnect => Control::Reconnect,
        AppCmd::LockAll => {
            lock_local_and_peer(shared);
            Control::Continue
        }
        AppCmd::Exit => {
            shared.exit.store(true, Ordering::SeqCst);
            Control::Exit
        }
    }
}

fn check_commands(shared: &Shared, rx: &Receiver<AppCmd>) -> Control {
    let mut result = Control::Continue;
    while let Ok(cmd) = rx.try_recv() {
        match handle_command(shared, cmd) {
            Control::Continue => {}
            other => result = other,
        }
    }
    if !shared.enabled.load(Ordering::SeqCst) && !matches!(result, Control::Exit) {
        result = Control::Reconnect;
    }
    result
}

/// Result of a handshake run on its own thread.
type Pending = (TcpStream, SocketAddr, Result<CryptoSession>);

/// Handshakes running at once. Extra connections are refused so a host that
/// opens connections and stays silent cannot block the real slave.
const MAX_PENDING: u64 = 4;

fn server_loop(shared: &Shared, rx: &Receiver<AppCmd>, cfg: &Config) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", cfg.listen_port))
        .with_context(|| format!("listening on port {}", cfg.listen_port))?;
    listener.set_nonblocking(true)?;
    shared.log(format!(
        "Master listening on 0.0.0.0:{} ({})",
        cfg.listen_port,
        access_summary(cfg)
    ));
    let waiting = format!("Listening on port {} - waiting for slave", cfg.listen_port);
    shared.set_connected(false, "", &waiting);

    let (done_tx, done_rx) = bounded::<Pending>(MAX_PENDING as usize * 2);
    let pending = Arc::new(AtomicU64::new(0));

    loop {
        match check_commands(shared, rx) {
            Control::Continue => {}
            _ => return Ok(()),
        }
        if shared.exit.load(Ordering::SeqCst) || !shared.enabled.load(Ordering::SeqCst) {
            return Ok(());
        }
        if *shared.config.read().unwrap() != *cfg {
            // New pairing key, port or role: listen again with them.
            return Ok(());
        }

        // A handshake finished on its thread: serve it here.
        if let Ok((stream, addr, result)) = done_rx.try_recv() {
            match result {
                Ok(session) => {
                    shared.log(format!("Paired with {addr}"));
                    let label = match &cfg.paired {
                        Some(p) => format!("{} ({addr})", p.name),
                        None => addr.to_string(),
                    };
                    shared.set_connected(true, &label, "Connected");
                    if let Err(err) = serve(shared, rx, stream, session, addr, true) {
                        shared.log(format!("Session with {addr} ended: {err:#}"));
                    }
                    shared.set_connected(false, "", &waiting);
                    // Handshakes that completed while we were busy are stale:
                    // the slave has given up on them and will reconnect.
                    while let Ok((stale, _, _)) = done_rx.try_recv() {
                        let _ = stale.shutdown(Shutdown::Both);
                    }
                }
                Err(err) => {
                    shared.log(format!("Pairing with {addr} failed: {err:#}"));
                    shared.set_message(format!("Pairing failed: {err}"));
                    let _ = stream.shutdown(Shutdown::Both);
                }
            }
            continue;
        }

        match listener.accept() {
            Ok((stream, addr)) => {
                if !cfg.allows(addr.ip(), peer_name(shared, cfg, addr.ip()).as_deref()) {
                    shared.log(format!(
                        "Refused connection from {addr}: not allowed by Access control"
                    ));
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                if pending.load(Ordering::SeqCst) >= MAX_PENDING {
                    shared.log(format!(
                        "Refused connection from {addr}: too many pending handshakes"
                    ));
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                shared.log(format!("Incoming connection from {addr}"));
                if let Err(err) = stream.set_nonblocking(false) {
                    shared.log(format!("Could not configure socket: {err}"));
                }
                let handshake_cfg = cfg.clone();
                let done_tx = done_tx.clone();
                let pending = pending.clone();
                pending.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    let result = server_handshake(&stream, &handshake_cfg);
                    pending.fetch_sub(1, Ordering::SeqCst);
                    if let Err(err) = done_tx.try_send((stream, addr, result)) {
                        let (stream, _, _) = err.into_inner();
                        let _ = stream.shutdown(Shutdown::Both);
                    }
                });
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(err).context("accepting connection"),
        }
    }
}

/// Where the master is now: for a paired master, the address it announces on
/// the LAN (falling back to where it was last seen); otherwise the typed address.
fn resolve_master(shared: &Shared, cfg: &Config) -> Option<SocketAddr> {
    match &cfg.paired {
        Some(peer) => {
            crate::discovery::lookup(shared, &peer.id).or_else(|| peer.address.parse().ok())
        }
        None => cfg.peer_addr(),
    }
}

fn client_loop(shared: &Shared, rx: &Receiver<AppCmd>, cfg: &Config) -> Result<()> {
    if cfg.paired.is_none() && cfg.peer_addr().is_none() {
        bail!("invalid master address; use host or host:port");
    }
    let master_name = cfg.paired.as_ref().map(|p| p.name.clone());
    let mut last_error: Option<String> = None;
    let mut logged_target: Option<SocketAddr> = None;
    loop {
        match check_commands(shared, rx) {
            Control::Continue => {}
            _ => return Ok(()),
        }
        if shared.exit.load(Ordering::SeqCst) || !shared.enabled.load(Ordering::SeqCst) {
            return Ok(());
        }

        let Some(peer) = resolve_master(shared, cfg) else {
            let name = master_name.as_deref().unwrap_or("the master");
            shared.set_connected(false, "", &format!("Looking for {name} on the network"));
            match wait_command(shared, rx, RETRY_DELAY) {
                Control::Continue => continue,
                _ => return Ok(()),
            }
        };
        if logged_target != Some(peer) {
            shared.log(format!("Slave connecting to {peer}"));
            logged_target = Some(peer);
        }
        let label = match &master_name {
            Some(name) => format!("{name} ({peer})"),
            None => peer.to_string(),
        };

        if !cfg.allows(peer.ip(), peer_name(shared, cfg, peer.ip()).as_deref()) {
            shared.set_connected(
                false,
                &label,
                &format!("{label} is not allowed by Access control (Security page)"),
            );
            match wait_command(shared, rx, RETRY_DELAY) {
                Control::Continue => continue,
                _ => return Ok(()),
            }
        }
        shared.set_connected(false, &label, &format!("Connecting to {label}"));
        let pairing_failed = match TcpStream::connect_timeout(&peer, Duration::from_secs(3)) {
            Ok(stream) => match client_handshake(&stream, cfg) {
                Ok(session) => {
                    shared.log(format!("Paired with master {peer}"));
                    shared.set_connected(true, &label, "Connected");
                    if let Err(err) = serve(shared, rx, stream, session, peer, false) {
                        shared.log(format!("Session with {peer} ended: {err:#}"));
                    }
                    return Ok(());
                }
                Err(err) => {
                    let text = format!("Pairing with {peer} failed: {err:#}");
                    if last_error.as_deref() != Some(text.as_str()) {
                        shared.log(text.clone());
                        last_error = Some(text);
                    }
                    shared.set_message(format!("Pairing failed: {err}"));
                    true
                }
            },
            Err(err) => {
                let text = format!("Cannot reach {peer}: {err}");
                if last_error.as_deref() != Some(text.as_str()) {
                    shared.log(text.clone());
                    last_error = Some(text);
                }
                shared.set_message(format!("Cannot reach {peer}: {err}"));
                false
            }
        };

        let delay = if pairing_failed {
            PAIRING_RETRY_DELAY
        } else {
            RETRY_DELAY
        };
        match wait_command(shared, rx, delay) {
            Control::Exit => return Ok(()),
            Control::Reconnect => return Ok(()),
            Control::Continue => {}
        }
    }
}

pub(crate) fn server_handshake(stream: &TcpStream, cfg: &Config) -> Result<CryptoSession> {
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).ok();
    stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)).ok();
    let mut writer = stream.try_clone()?;

    let salt = random_salt();
    let challenge = random_challenge();
    writer.write_all(&proto::MAGIC)?;
    writer.write_all(&salt)?;
    writer.write_all(&challenge)?;
    writer.flush()?;

    let key = derive_key(&salt, &cfg.session_secret());
    let mut session = CryptoSession::new(key, DIR_SERVER_TO_CLIENT, DIR_CLIENT_TO_SERVER);
    let auth: Handshake = session.read(&mut writer).context("reading client proof")?;
    let proof = match auth {
        Handshake::Client { proof } => proof,
        _ => bail!("unexpected handshake message"),
    };
    let expected = client_proof(&key, &challenge);
    if !verify_proof(&expected, &proof) {
        bail!("incorrect pairing code");
    }

    let reply = Handshake::ServerOk {
        proof: server_proof(&key, &challenge).to_vec(),
    };
    session
        .write(&mut writer, &reply)
        .context("sending server proof")?;
    Ok(session)
}

pub(crate) fn client_handshake(stream: &TcpStream, cfg: &Config) -> Result<CryptoSession> {
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).ok();
    stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)).ok();
    let mut io = stream.try_clone()?;

    let mut magic = [0u8; 4];
    io.read_exact(&mut magic)?;
    if magic != proto::MAGIC {
        if &magic[..3] == b"ISW" {
            bail!("the other PC runs a different version of InSwitch; install the same version on both PCs");
        }
        bail!("not an InSwitch master (bad magic)");
    }
    let mut salt = [0u8; 16];
    let mut challenge = [0u8; 32];
    io.read_exact(&mut salt)?;
    io.read_exact(&mut challenge)?;

    let key = derive_key(&salt, &cfg.session_secret());
    let mut session = CryptoSession::new(key, DIR_CLIENT_TO_SERVER, DIR_SERVER_TO_CLIENT);
    let auth = Handshake::Client {
        proof: client_proof(&key, &challenge).to_vec(),
    };
    session
        .write(&mut io, &auth)
        .context("sending client proof")?;
    let reply: Handshake = session.read(&mut io).map_err(|err| {
        if is_disconnect(&err) {
            anyhow::anyhow!("master closed the connection after the proof (wrong pairing code?)")
        } else {
            err.context("reading server proof")
        }
    })?;
    let proof = match reply {
        Handshake::ServerOk { proof } => proof,
        _ => bail!("unexpected handshake message"),
    };
    if !verify_proof(&server_proof(&key, &challenge), &proof) {
        bail!("master failed authentication");
    }
    Ok(session)
}

fn is_disconnect(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .map(|e| {
                matches!(
                    e.kind(),
                    ErrorKind::UnexpectedEof
                        | ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                        | ErrorKind::NotConnected
                )
            })
            .unwrap_or(false)
    })
}

fn serve(
    shared: &Shared,
    rx: &Receiver<AppCmd>,
    stream: TcpStream,
    session: CryptoSession,
    peer: SocketAddr,
    is_server: bool,
) -> Result<()> {
    // Blocking reads. A short read timeout can abandon a partially read frame
    // and desynchronise the encrypted stream, so the reader thread below keeps
    // blocking while the control loop polls for commands.
    stream.set_read_timeout(None).ok();
    stream.set_write_timeout(Some(Duration::from_secs(6))).ok();

    let (send_crypto, recv_crypto) = session.split();
    let mut write_stream = stream.try_clone()?;
    let read_stream = stream.try_clone()?;
    let (tx_out, rx_out) = bounded::<Msg>(2048);
    let (msg_tx, msg_rx) = bounded::<Result<Msg>>(512);
    let id = shared.net.install(tx_out.clone());
    *shared.peer_ip.lock().unwrap() = Some(peer.ip());
    input::set_connected(true);
    if shared.config.read().map(|c| c.keep_awake).unwrap_or(false) {
        crate::platform::keep_awake(true);
    }

    let failed = Arc::new(AtomicBool::new(false));
    let writer_failed = failed.clone();
    let writer = thread::spawn(move || {
        let mut crypto = send_crypto;
        while let Ok(msg) = rx_out.recv() {
            if let Err(err) = proto::write_frame(&mut write_stream, &mut crypto, &msg) {
                eprintln!("writer stopped: {err:#}");
                writer_failed.store(true, Ordering::SeqCst);
                let _ = write_stream.shutdown(Shutdown::Both);
                break;
            }
        }
    });

    let reader = thread::spawn(move || {
        crate::platform::boost_current_thread(false);
        let mut stream = read_stream;
        let mut crypto = recv_crypto;
        loop {
            match proto::read_frame::<_, Msg>(&mut stream, &mut crypto) {
                Ok(msg) => {
                    if msg_tx.send(Ok(msg)).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = msg_tx.send(Err(err));
                    break;
                }
            }
        }
    });

    shared.set_forwarding(false);
    // Tell the other PC about this PC's monitors; the master also says where
    // the two desktops touch (updated once the slave's monitors arrive).
    let _ = shared.net.send(Msg::Screens(crate::monitors::screens()));
    if is_server {
        push_layout(shared);
    }
    let result = session_loop(shared, rx, &msg_rx, &failed, is_server, &peer);

    // Always tear the session down, however the loop ended, so a peer that
    // stops responding cannot leave input captured or threads behind.
    shared.net.clear(id);
    // Dropping the last sender ends the writer thread.
    drop(tx_out);
    let _ = stream.shutdown(Shutdown::Both);
    // Drain the reader so it can finish even if it is blocked on a send.
    for _ in 0..200 {
        if reader.is_finished() {
            break;
        }
        let _ = msg_rx.recv_timeout(Duration::from_millis(25));
    }
    let _ = reader.join();
    let _ = writer.join();
    shared.set_connected(false, "", "Disconnected");
    shared.set_forwarding(false);
    shared.set_latency(None);
    crate::platform::keep_awake(false);
    *shared.peer_ip.lock().unwrap() = None;
    input::set_connected(false);
    input::connection_lost(shared);
    shared.log("Disconnected");
    result
}

fn session_loop(
    shared: &Shared,
    rx: &Receiver<AppCmd>,
    msg_rx: &Receiver<Result<Msg>>,
    failed: &AtomicBool,
    is_server: bool,
    peer: &SocketAddr,
) -> Result<()> {
    let mut last_recv = Instant::now();
    let mut last_ping = Instant::now();
    let mut last_error = String::new();

    loop {
        if shared.exit.load(Ordering::SeqCst) || !shared.enabled.load(Ordering::SeqCst) {
            return Ok(());
        }
        if failed.load(Ordering::SeqCst) {
            bail!("sending to peer failed");
        }
        match check_commands(shared, rx) {
            Control::Continue => {}
            Control::Reconnect | Control::Exit => return Ok(()),
        }

        if input::take_display_changed() {
            shared.log("Monitor arrangement changed");
            let _ = shared.net.send(Msg::Screens(crate::monitors::screens()));
            if is_server {
                push_layout(shared);
            }
        }

        match msg_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(msg)) => {
                last_recv = Instant::now();
                if let Err(err) = handle_message(shared, msg, is_server, peer) {
                    let text = format!("{err:#}");
                    if text != last_error {
                        shared.log(format!("Protocol: {text}"));
                        last_error = text;
                    }
                }
            }
            Ok(Err(err)) => {
                if is_disconnect(&err) {
                    return Ok(());
                }
                if is_timeout(&err) {
                    continue;
                }
                return Err(err).context("reading from peer");
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(()),
        }

        if last_ping.elapsed() >= HEARTBEAT {
            let now = unix_millis();
            let _ = shared.net.send(Msg::Ping(now));
            last_ping = Instant::now();
        }
        if last_recv.elapsed() > PEER_TIMEOUT {
            bail!("peer stopped responding");
        }
    }
}

fn access_summary(cfg: &Config) -> String {
    use crate::config::AccessMode;
    match cfg.access_mode {
        AccessMode::Anyone => "any paired computer may connect".into(),
        AccessMode::Listed => format!("only {} may connect", cfg.allowed_slaves),
        AccessMode::Subnet => format!(
            "only computers on {}/{} may connect",
            cfg.access_network, cfg.access_mask
        ),
        AccessMode::Nobody => "no computer may connect".into(),
    }
}

/// The other PC's name, when discovery or the pairing tells us.
pub fn peer_name(shared: &Shared, cfg: &Config, ip: std::net::IpAddr) -> Option<String> {
    let ip = match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    if let Some(found) = shared
        .nearby
        .lock()
        .unwrap()
        .iter()
        .find(|n| n.ip == ip)
        .map(|n| n.name.clone())
    {
        return Some(found);
    }
    cfg.paired
        .as_ref()
        .filter(|p| {
            p.address
                .parse::<SocketAddr>()
                .map(|a| a.ip() == ip)
                .unwrap_or(false)
        })
        .map(|p| p.name.clone())
}

/// Asks the other PC to shut down. False when not connected.
pub fn request_peer_shutdown(shared: &Shared) -> bool {
    let from = shared.config.read().unwrap().display_name();
    shared.net.send(Msg::Shutdown { from })
}

/// Master: works out the layout from the config and this PC's monitors,
/// uses it, and sends it to the slave.
pub fn push_layout(shared: &Shared) {
    let cfg = shared.config.read().unwrap().clone();
    if cfg.role != Role::Master {
        return;
    }
    let layout = crate::layout::for_master(&cfg, crate::monitors::screens());
    let msg = Msg::Layout {
        master: layout.master.clone(),
        offset: layout.offset,
    };
    input::set_layout(Some(layout));
    let _ = shared.net.send(msg);
}

/// Remembers the other PC's monitors (and, on the slave, the master's
/// placement) so Monitor setup can show them while offline.
fn store_peer_layout(
    shared: &Shared,
    screens: Vec<crate::config::ScreenRect>,
    offset: Option<[i32; 2]>,
) {
    let mut cfg = shared.config.read().unwrap().clone();
    let mut changed = cfg.peer_screens != screens;
    cfg.peer_screens = screens;
    if let Some(offset) = offset {
        changed |= cfg.layout_offset != Some(offset);
        cfg.layout_offset = Some(offset);
    }
    if !changed {
        return;
    }
    if let Err(err) = cfg.save(&shared.config_path) {
        shared.log(format!("Could not save the monitor layout: {err:#}"));
    }
    *shared.config.write().unwrap() = cfg;
    shared.config_gen.fetch_add(1, Ordering::SeqCst);
}

fn handle_message(shared: &Shared, msg: Msg, is_server: bool, peer: &SocketAddr) -> Result<()> {
    match msg {
        Msg::Ping(value) => {
            let _ = shared.net.send(Msg::Pong(value));
        }
        Msg::Pong(sent) => {
            let rtt = unix_millis().saturating_sub(sent);
            shared.set_latency(Some(rtt.min(60_000) as u32));
        }
        Msg::Clipboard { text, image } => {
            let (enabled, want_text, want_images) = shared
                .config
                .read()
                .map(|cfg| (cfg.clipboard, cfg.clipboard_text, cfg.clipboard_images))
                .unwrap_or((false, false, false));
            let text = text.filter(|_| want_text);
            let image = image.filter(|_| want_images);
            if enabled && (text.is_some() || image.is_some()) {
                if let Err(err) = shared
                    .clipboard_tx
                    .try_send(crate::clipboard::ClipboardCmd::Remote { text, image })
                {
                    shared.log(format!("Clipboard queue full, dropped update: {err}"));
                }
            }
        }
        Msg::FilesOffer {
            offer,
            names,
            count,
            bytes,
        } => {
            crate::files::on_offer(offer, names, count, bytes);
        }
        Msg::Lock => {
            shared.log("The master locked this PC (shortcut)");
            crate::platform::lock_workstation();
        }
        Msg::TaskManager => {
            shared.log("The master opened Task Manager (shortcut)");
            crate::platform::open_task_manager();
        }
        Msg::LockAll => {
            let sync = shared.config.read().map(|c| c.sync_lock).unwrap_or(true);
            if sync {
                shared.log("Peer asked to lock this PC");
                crate::platform::lock_workstation();
            } else {
                shared.log("Ignored lock request from peer (lock sync is off)");
            }
        }
        Msg::Enter { pos, resume } if !is_server => {
            input::begin_inject(shared, pos, resume);
        }
        Msg::Mirror { on, primary_only } if !is_server => {
            input::slave_mirror(shared, on, primary_only);
        }
        Msg::MirrorMove { x, y } if !is_server && input::is_injecting() => {
            input::mirror_move(x, y);
        }
        Msg::PlayKeys(keys) => {
            if keys.len() > 10_000 {
                bail!("peer sent too many keys");
            }
            input::play_from_peer(shared, keys);
        }
        Msg::Leave { pos } if is_server => {
            input::release_remote(shared, pos, true);
            shared.set_message(format!("Connected to {peer}"));
        }
        Msg::Screens(screens) => {
            if screens.is_empty() || screens.len() > 16 {
                bail!("peer sent an invalid monitor list");
            }
            store_peer_layout(shared, screens, None);
            if is_server {
                push_layout(shared);
            }
        }
        Msg::Layout { master, offset } if !is_server => {
            if master.is_empty() || master.len() > 16 {
                bail!("master sent an invalid layout");
            }
            input::set_layout(Some(crate::layout::Layout {
                master: master.clone(),
                slave: crate::monitors::screens(),
                offset,
            }));
            store_peer_layout(shared, master, Some([offset.0, offset.1]));
        }
        Msg::Key {
            vk,
            scan,
            flags,
            down,
        } if !is_server && input::is_injecting() => {
            if down {
                input::check_blocked_target(shared);
            }
            input::inject_key(vk, scan, flags, down);
        }
        Msg::MouseButton { button, down } if !is_server && input::is_injecting() => {
            if down {
                input::check_blocked_target(shared);
            }
            input::inject_button(button, down);
        }
        Msg::Shutdown { from } => {
            let action = shared
                .config
                .read()
                .map(|c| c.on_remote_shutdown)
                .unwrap_or(crate::config::ShutdownAction::Ignore);
            match action {
                crate::config::ShutdownAction::Shutdown => {
                    shared.log(format!("{from} asked this PC to shut down"));
                    if let Err(err) =
                        crate::platform::shutdown_pc(&format!("InSwitch: shut down by {from}"))
                    {
                        shared.log(format!("Could not shut down: {err:#}"));
                    }
                }
                crate::config::ShutdownAction::Sleep => {
                    shared.log(format!("{from} asked this PC to shut down; going to sleep"));
                    crate::platform::sleep_pc();
                }
                crate::config::ShutdownAction::Ignore => {
                    shared.log(format!("Ignored a shutdown request from {from}"));
                }
            }
        }
        Msg::Wheel { delta, horizontal } if !is_server && input::is_injecting() => {
            input::inject_wheel(delta, horizontal);
        }
        Msg::MouseMoveRel { dx, dy } if !is_server && input::is_injecting() => {
            input::inject_mouse_move(shared, dx, dy);
        }
        Msg::ReleaseAll if !is_server => {
            // The master took control back without a pointer transition
            // (emergency release or shortcut): give this PC its input back.
            input::remote_released(shared);
        }
        _ => {}
    }
    Ok(())
}

fn lock_local_and_peer(shared: &Shared) {
    let _ = shared.net.send(Msg::LockAll);
    crate::platform::lock_workstation();
}

fn is_timeout(err: &anyhow::Error) -> bool {
    err.downcast_ref::<std::io::Error>()
        .map(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
        .unwrap_or(false)
}

fn unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Edge, Role};

    fn test_config(code: &str) -> Config {
        Config {
            role: Role::Master,
            listen_port: 45873,
            peer: String::new(),
            pairing_code: code.to_string(),
            edge: Edge::Right,
            clipboard: false,
            ..Config::default()
        }
    }

    #[test]
    fn handshake_and_bidirectional_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_cfg = test_config("TESTCODE1234");
        let client_cfg = test_config("TESTCODE1234");

        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut session = server_handshake(&stream, &server_cfg).unwrap();
            let msg: Msg = session.read(&mut stream.try_clone().unwrap()).unwrap();
            assert!(matches!(msg, Msg::Ping(7)));
            let (mut send, _recv) = session.split();
            proto::write_frame(&mut stream.try_clone().unwrap(), &mut send, &Msg::Pong(7)).unwrap();
        });

        let stream = TcpStream::connect(addr).unwrap();
        let session = client_handshake(&stream, &client_cfg).unwrap();
        let (mut send, mut recv) = session.split();
        proto::write_frame(&mut stream.try_clone().unwrap(), &mut send, &Msg::Ping(7)).unwrap();
        let msg: Msg = proto::read_frame(&mut stream.try_clone().unwrap(), &mut recv).unwrap();
        assert!(matches!(msg, Msg::Pong(7)));
        server.join().unwrap();
    }

    #[test]
    fn wrong_pairing_code_is_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_cfg = test_config("TESTCODE1234");
        let client_cfg = test_config("WRONGCODE999");

        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            assert!(server_handshake(&stream, &server_cfg).is_err());
        });

        let stream = TcpStream::connect(addr).unwrap();
        assert!(client_handshake(&stream, &client_cfg).is_err());
        server.join().unwrap();
    }
}
