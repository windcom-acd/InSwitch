use crate::clipboard::ClipboardCmd;
use crate::config::{Config, Role};
use crate::net::NetHandle;
use crossbeam_channel::Sender;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCmd {
    Reload,
    Reconnect,
    LockAll,
    Exit,
}

#[derive(Default)]
pub struct Status {
    pub connected: bool,
    pub forwarding: bool,
    pub peer: String,
    pub message: String,
    /// Round-trip time of the last heartbeat, in milliseconds.
    pub latency_ms: Option<u32>,
}

pub struct Shared {
    pub config: RwLock<Config>,
    pub status: Mutex<Status>,
    pub net: NetHandle,
    pub clipboard_tx: Sender<ClipboardCmd>,
    pub cmd_tx: Sender<AppCmd>,
    pub logs: Mutex<VecDeque<String>>,
    log_file: Mutex<Option<File>>,
    pub exit: AtomicBool,
    pub enabled: AtomicBool,
    pub config_path: PathBuf,
    /// PCs found on the LAN by discovery.
    pub nearby: Mutex<Vec<crate::discovery::NearbyPeer>>,
    pub pairing: Mutex<crate::pairing::PairingState>,
    /// Bumped when something other than the settings window changes the
    /// config (pairing), so the window reloads it.
    pub config_gen: AtomicU64,
    /// An app running as administrator that blocked input, and when.
    pub blocked_app: Mutex<Option<(String, std::time::Instant)>>,
    /// Address of the connected PC, for file downloads.
    pub peer_ip: Mutex<Option<std::net::IpAddr>>,
    /// Files this PC offered to the other PC.
    pub file_offer: Mutex<Option<crate::files::Offer>>,
    /// The latest file download, shown on Home.
    pub transfer: Mutex<Option<crate::files::Transfer>>,
    /// Update check and install progress.
    pub update: Mutex<crate::update::UpdateState>,
}

impl Shared {
    pub fn new(
        config: Config,
        config_path: PathBuf,
        clipboard_tx: Sender<ClipboardCmd>,
        cmd_tx: Sender<AppCmd>,
    ) -> Self {
        let log_path = config_path.with_file_name("inswitch.log");
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(meta) = std::fs::metadata(&log_path) {
            if meta.len() > 2 * 1024 * 1024 {
                let _ = std::fs::remove_file(&log_path);
            }
        }
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .ok();
        let message = match config.role {
            Role::Master => "Master: waiting for the slave".to_string(),
            Role::Slave => "Slave: waiting to connect".to_string(),
        };
        Self {
            config: RwLock::new(config),
            status: Mutex::new(Status {
                message,
                ..Default::default()
            }),
            net: NetHandle::default(),
            clipboard_tx,
            cmd_tx,
            logs: Mutex::new(VecDeque::with_capacity(300)),
            log_file: Mutex::new(log_file),
            exit: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            config_path,
            nearby: Mutex::new(Vec::new()),
            pairing: Mutex::new(Default::default()),
            config_gen: AtomicU64::new(0),
            blocked_app: Mutex::new(None),
            peer_ip: Mutex::new(None),
            file_offer: Mutex::new(None),
            transfer: Mutex::new(None),
            update: Mutex::new(Default::default()),
        }
    }

    pub fn log(&self, message: impl AsRef<str>) {
        let message = message.as_ref();
        let line = format!("{} {}", timestamp(), message);
        eprintln!("{line}");
        if let Ok(mut logs) = self.logs.lock() {
            if logs.len() >= 300 {
                logs.pop_front();
            }
            logs.push_back(line.clone());
        }
        if let Ok(mut file) = self.log_file.lock() {
            if let Some(file) = file.as_mut() {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
        }
    }

    pub fn set_connected(&self, connected: bool, peer: &str, message: &str) {
        let mut status = self.status.lock().unwrap();
        status.connected = connected;
        status.peer = peer.to_string();
        status.message = message.to_string();
        if !connected {
            status.forwarding = false;
        }
    }

    pub fn set_forwarding(&self, forwarding: bool) {
        self.status.lock().unwrap().forwarding = forwarding;
    }

    pub fn set_latency(&self, latency_ms: Option<u32>) {
        self.status.lock().unwrap().latency_ms = latency_ms;
    }

    pub fn latency(&self) -> Option<u32> {
        self.status.lock().unwrap().latency_ms
    }

    pub fn set_message(&self, message: impl Into<String>) {
        self.status.lock().unwrap().message = message.into();
    }

    pub fn snapshot_status(&self) -> (bool, bool, String, String) {
        let s = self.status.lock().unwrap();
        (s.connected, s.forwarding, s.peer.clone(), s.message.clone())
    }

    pub fn logs_text(&self) -> String {
        self.logs
            .lock()
            .map(|logs| logs.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    pub fn request_exit(&self) {
        self.exit.store(true, Ordering::SeqCst);
        self.enabled.store(false, Ordering::SeqCst);
        let _ = self.cmd_tx.try_send(AppCmd::Exit);
    }
}

#[cfg(windows)]
fn timestamp() -> String {
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st);
    }
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

#[cfg(not(windows))]
fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let s = secs % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Local date and time for folder names, such as "2026-12-01 10-37-05".
#[cfg(windows)]
pub fn file_stamp() -> String {
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

#[cfg(not(windows))]
pub fn file_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    secs.to_string()
}
