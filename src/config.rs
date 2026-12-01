use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 45873;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Master,
    Slave,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Role::Master => f.write_str("Master"),
            Role::Slave => f.write_str("Slave"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub fn opposite(self) -> Edge {
        match self {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Edge::Left => "Left",
            Edge::Right => "Right",
            Edge::Top => "Top",
            Edge::Bottom => "Bottom",
        }
    }
}

/// A monitor rectangle in desktop pixels (right and bottom exclusive).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    #[serde(default)]
    pub primary: bool,
}

impl ScreenRect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
            primary: false,
        }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn moved(&self, (dx, dy): (i32, i32)) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
            primary: self.primary,
        }
    }

    /// The nearest point inside the rectangle.
    pub fn clamp(&self, (x, y): (i32, i32)) -> (i32, i32) {
        (
            x.clamp(self.left, (self.right - 1).max(self.left)),
            y.clamp(self.top, (self.bottom - 1).max(self.top)),
        )
    }
}

/// How the pointer has to behave at the edge before control moves to the slave.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransitionMode {
    /// Switch as soon as the pointer pushes past the edge.
    Immediate,
    /// Keep pushing against the edge for `transition_delay_ms`.
    Delay,
    /// Touch the edge, move away, and touch it again within half a second.
    DoubleTap,
}

impl TransitionMode {
    pub const ALL: [TransitionMode; 3] = [
        TransitionMode::Immediate,
        TransitionMode::Delay,
        TransitionMode::DoubleTap,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TransitionMode::Immediate => "Immediately",
            TransitionMode::Delay => "After a delay",
            TransitionMode::DoubleTap => "Double-tap the edge",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            TransitionMode::Immediate => 0,
            TransitionMode::Delay => 1,
            TransitionMode::DoubleTap => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => TransitionMode::Delay,
            2 => TransitionMode::DoubleTap,
            _ => TransitionMode::Immediate,
        }
    }
}

/// Modifier key that must be held for an edge transition to happen.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Modifier {
    None,
    Ctrl,
    Shift,
    Alt,
}

impl Modifier {
    pub const ALL: [Modifier; 4] = [
        Modifier::None,
        Modifier::Ctrl,
        Modifier::Shift,
        Modifier::Alt,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Modifier::None => "Not required",
            Modifier::Ctrl => "Ctrl",
            Modifier::Shift => "Shift",
            Modifier::Alt => "Alt",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Modifier::None => 0,
            Modifier::Ctrl => 1,
            Modifier::Shift => 2,
            Modifier::Alt => 3,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Theme::System => "Use system setting",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// Which computers may connect to this PC (as its master or slave) and pair
/// with it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    Anyone,
    Listed,
    Subnet,
    Nobody,
}

/// What this PC does when the other PC asks it to shut down.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShutdownAction {
    Shutdown,
    Sleep,
    Ignore,
}

impl ShutdownAction {
    pub const ALL: [ShutdownAction; 3] = [
        ShutdownAction::Shutdown,
        ShutdownAction::Sleep,
        ShutdownAction::Ignore,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShutdownAction::Shutdown => "Shut down",
            ShutdownAction::Sleep => "Sleep",
            ShutdownAction::Ignore => "Ignore it",
        }
    }
}

/// Where a macro or key binding types its keys.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum KeyTarget {
    /// The PC the keyboard currently controls.
    #[default]
    Active,
    This,
    Other,
}

impl KeyTarget {
    pub const ALL: [KeyTarget; 3] = [KeyTarget::Active, KeyTarget::This, KeyTarget::Other];

    pub fn label(self) -> &'static str {
        match self {
            KeyTarget::Active => "The PC being controlled",
            KeyTarget::This => "This PC",
            KeyTarget::Other => "The other PC",
        }
    }
}

/// One recorded key press or release.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacroKey {
    pub vk: u16,
    pub scan: u16,
    pub extended: bool,
    pub down: bool,
}

/// Recorded keystrokes replayed by a shortcut.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Macro {
    pub name: String,
    pub hotkey: Hotkey,
    pub target: KeyTarget,
    pub keys: Vec<MacroKey>,
}

/// A shortcut that sends another key combination.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Binding {
    pub trigger: Hotkey,
    pub target: KeyTarget,
    pub output: Hotkey,
}

/// What mirroring copies to the slave.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MirrorInput {
    #[default]
    Both,
    Keyboard,
    Mouse,
}

impl MirrorInput {
    pub const ALL: [MirrorInput; 3] = [MirrorInput::Both, MirrorInput::Keyboard, MirrorInput::Mouse];

    pub fn label(self) -> &'static str {
        match self {
            MirrorInput::Both => "Keyboard and mouse",
            MirrorInput::Keyboard => "Keyboard only",
            MirrorInput::Mouse => "Mouse only",
        }
    }

    pub fn keyboard(self) -> bool {
        self != MirrorInput::Mouse
    }

    pub fn mouse(self) -> bool {
        self != MirrorInput::Keyboard
    }
}

/// Where the slave's pointer appears when a shortcut switches to it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyCursor {
    #[default]
    Center,
    Last,
}

impl HotkeyCursor {
    pub const ALL: [HotkeyCursor; 2] = [HotkeyCursor::Center, HotkeyCursor::Last];

    pub fn label(self) -> &'static str {
        match self {
            HotkeyCursor::Center => "Centre of the main screen",
            HotkeyCursor::Last => "Where it was last",
        }
    }
}

/// Keys and combinations a binding sends, expanded to presses and releases.
pub fn expand_hotkey(h: Hotkey) -> Vec<MacroKey> {
    let key = |vk: u32, down: bool| MacroKey {
        vk: vk as u16,
        scan: 0,
        extended: matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0xAD..=0xB3),
        down,
    };
    let mut mods = Vec::new();
    if h.ctrl {
        mods.push(0x11);
    }
    if h.alt {
        mods.push(0x12);
    }
    if h.shift {
        mods.push(0x10);
    }
    if h.win {
        mods.push(0x5B);
    }
    let mut out: Vec<MacroKey> = mods.iter().map(|&m| key(m, true)).collect();
    out.push(key(h.key, true));
    out.push(key(h.key, false));
    out.extend(mods.iter().rev().map(|&m| key(m, false)));
    out
}

/// A global keyboard shortcut. `key == 0` means the shortcut is disabled.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows virtual-key code.
    pub key: u32,
}

/// Keys offered for shortcuts: (virtual-key code, label).
pub const HOTKEY_KEYS: &[(u32, &str)] = &[
    (0, "None"),
    (0x70, "F1"),
    (0x71, "F2"),
    (0x72, "F3"),
    (0x73, "F4"),
    (0x74, "F5"),
    (0x75, "F6"),
    (0x76, "F7"),
    (0x77, "F8"),
    (0x78, "F9"),
    (0x79, "F10"),
    (0x7A, "F11"),
    (0x7B, "F12"),
    (0x25, "Left arrow"),
    (0x26, "Up arrow"),
    (0x27, "Right arrow"),
    (0x28, "Down arrow"),
    (0x2D, "Insert"),
    (0x24, "Home"),
    (0x23, "End"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x91, "Scroll Lock"),
    (0x13, "Pause"),
    (0x31, "1"),
    (0x32, "2"),
    (0x33, "3"),
    (0x34, "4"),
    (0x35, "5"),
    (0x36, "6"),
    (0x37, "7"),
    (0x38, "8"),
    (0x39, "9"),
    (0x30, "0"),
    (0x41, "A"),
    (0x42, "B"),
    (0x43, "C"),
    (0x44, "D"),
    (0x45, "E"),
    (0x46, "F"),
    (0x47, "G"),
    (0x48, "H"),
    (0x49, "I"),
    (0x4A, "J"),
    (0x4B, "K"),
    (0x4C, "L"),
    (0x4D, "M"),
    (0x4E, "N"),
    (0x4F, "O"),
    (0x50, "P"),
    (0x51, "Q"),
    (0x52, "R"),
    (0x53, "S"),
    (0x54, "T"),
    (0x55, "U"),
    (0x56, "V"),
    (0x57, "W"),
    (0x58, "X"),
    (0x59, "Y"),
    (0x5A, "Z"),
    (0x20, "Space"),
    (0x0D, "Enter"),
    (0x09, "Tab"),
    (0x1B, "Esc"),
    (0x08, "Backspace"),
    (0x2E, "Delete"),
    (0x2C, "Print Screen"),
    (0x03, "Break"),
    (0xAD, "Volume mute"),
    (0xAE, "Volume down"),
    (0xAF, "Volume up"),
    (0xB3, "Play / pause"),
    (0xB0, "Next track"),
    (0xB1, "Previous track"),
];

pub fn key_label(vk: u32) -> String {
    HOTKEY_KEYS
        .iter()
        .find(|(code, _)| *code == vk)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| format!("Key 0x{vk:02X}"))
}

impl Hotkey {
    #[cfg(test)]
    pub const fn new(ctrl: bool, alt: bool, shift: bool, key: u32) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            win: false,
            key,
        }
    }

    pub fn enabled(&self) -> bool {
        self.key != 0
    }

    /// Compact form used by the input hook: vk | ctrl<<8 | alt<<9 | shift<<10 | win<<11.
    pub fn packed(&self) -> u32 {
        if self.key == 0 {
            return 0;
        }
        (self.key & 0xFF)
            | (self.ctrl as u32) << 8
            | (self.alt as u32) << 9
            | (self.shift as u32) << 10
            | (self.win as u32) << 11
    }

    pub fn label(&self) -> String {
        if !self.enabled() {
            return "Not set".into();
        }
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(key_label(self.key));
        parts.join(" + ")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Master listens and owns the physical keyboard/mouse; slave receives input.
    pub role: Role,
    /// TCP port used by the master.
    pub listen_port: u16,
    /// "host:port" of the master, used by the slave. Port may be omitted.
    pub peer: String,
    /// Shared secret. Both machines must use exactly the same value.
    pub pairing_code: String,
    /// Screen edge of the master that leads to the slave.
    pub edge: Edge,
    /// Monitor used for transitions (device name such as `\\.\DISPLAY2`).
    /// Empty means the outer edge of the whole desktop. On the master this is
    /// the monitor whose edge leads to the slave; on the slave it is the monitor
    /// where the pointer arrives and leaves.
    pub monitor: String,
    /// The other PC's monitors as last reported over the connection, in its
    /// own desktop coordinates. Shown on Monitor setup while offline.
    pub peer_screens: Vec<ScreenRect>,
    /// Where the slave's desktop sits relative to the master's: added to a
    /// slave coordinate it gives the master coordinate of the same point.
    /// Unset means "next to `monitor` on `edge`", worked out automatically.
    pub layout_offset: Option<[i32; 2]>,

    // Transitions
    pub transition_mode: TransitionMode,
    pub transition_delay_ms: u32,
    /// Pixels at each end of the edge that never trigger a transition.
    pub corner_dead_zone: u32,
    pub block_while_button_down: bool,
    pub require_modifier: Modifier,
    pub block_when_fullscreen: bool,

    // Shortcuts (master)
    pub hotkey_to_slave: Hotkey,
    pub hotkey_to_master: Hotkey,
    /// Locks the PC being controlled.
    pub hotkey_lock: Hotkey,
    /// Ctrl+Alt+Del for the slave: opens Task Manager there.
    pub hotkey_task_manager: Hotkey,
    /// Turns switching at the screen edge on and off.
    pub hotkey_toggle_edges: Hotkey,
    /// Give control back to the master after this many seconds without
    /// input (0: never).
    pub idle_return_secs: u32,
    /// Also forward input created by other software (remote desktop tools,
    /// macro and accessibility apps) to the slave.
    pub forward_synthetic: bool,
    /// Where the slave's pointer appears when a shortcut switches to it.
    pub hotkey_cursor: HotkeyCursor,
    /// Show a ripple where the pointer arrives.
    pub cursor_ripple: bool,
    /// Hide this PC's pointer while the other PC has control.
    pub hide_cursor_away: bool,
    /// Keep the edge-switching shortcut's choice after a restart.
    pub remember_edge_choice: bool,
    /// Edge switching was turned off by its shortcut (kept when remembered).
    pub edges_off: bool,
    /// No switching while this PC is used through Remote Desktop.
    pub pause_in_remote_desktop: bool,

    // Mirroring (master)
    pub mirror_input: MirrorInput,
    /// Absolute: the slave's pointer goes to the same relative spot.
    /// Relative: it moves by the same amount.
    pub mirror_absolute: bool,
    /// Map the pointer onto the slave's main screen only.
    pub mirror_primary_only: bool,
    /// Mirror the pointer only while it is on this PC's main screen.
    pub mirror_only_on_primary: bool,
    /// Relative mode: put the slave's pointer at the matching spot first.
    pub mirror_sync_cursor: bool,
    pub hotkey_mirror: Hotkey,

    // Macros and bindings
    pub macros: Vec<Macro>,
    pub macros_enabled: bool,
    pub bindings: Vec<Binding>,
    pub bindings_enabled: bool,

    // Slave pointer
    /// Pointer speed on the slave, in percent of the master's motion.
    pub slave_speed: u32,

    // Security
    /// Which computers may connect and pair.
    pub access_mode: AccessMode,
    /// Computer names or IP addresses allowed with `AccessMode::Listed`.
    pub allowed_slaves: String,
    /// Network and mask allowed with `AccessMode::Subnet`.
    pub access_network: String,
    pub access_mask: String,
    /// Restart elevated so apps that run as administrator can be controlled.
    pub run_as_admin: bool,
    /// Keep this PC from sleeping while connected.
    pub keep_awake: bool,
    pub on_remote_shutdown: ShutdownAction,
    /// Settings can only be changed while InSwitch runs as administrator.
    pub admin_only_settings: bool,

    // Clipboard and sync
    pub clipboard: bool,
    pub clipboard_text: bool,
    pub clipboard_images: bool,
    /// Copy files and folders copied in Explorer to the other PC.
    pub clipboard_files: bool,
    /// Largest file copy fetched automatically, in MB.
    pub file_copy_limit_mb: u32,
    /// Lock this PC when the peer asks for "Lock all PCs".
    pub sync_lock: bool,

    // General
    pub start_with_windows: bool,
    pub start_minimized: bool,
    /// Connect when InSwitch starts (otherwise it starts paused).
    pub start_connected: bool,
    /// Look for a newer version on GitHub every few hours.
    pub check_updates: bool,
    pub theme: Theme,

    // Identity and easy pairing
    /// Random identifier of this installation, announced on the LAN.
    pub device_id: String,
    /// Name shown to other PCs. Empty uses the Windows computer name.
    pub device_name: String,
    /// The PC paired with "Connect", if any. Takes precedence over the
    /// manual address and pairing code.
    pub paired: Option<PairedPeer>,
}

/// A PC paired through discovery. The key was agreed with X25519 and is
/// used in place of a typed pairing code.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PairedPeer {
    pub id: String,
    pub name: String,
    /// 32-byte shared key, hex encoded.
    pub key: String,
    /// Last address the peer was seen at, "ip:port". Only a fallback: the
    /// current address comes from discovery.
    #[serde(default)]
    pub address: String,
}

pub fn random_device_id() -> String {
    let bytes: [u8; 8] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "This PC".into())
}

impl Default for Config {
    fn default() -> Self {
        Self {
            role: Role::Master,
            listen_port: DEFAULT_PORT,
            peer: String::new(),
            pairing_code: random_code(),
            edge: Edge::Right,
            monitor: String::new(),
            peer_screens: Vec::new(),
            layout_offset: None,
            transition_mode: TransitionMode::Immediate,
            transition_delay_ms: 250,
            corner_dead_zone: 0,
            block_while_button_down: true,
            require_modifier: Modifier::None,
            block_when_fullscreen: false,
            hotkey_to_slave: Hotkey::default(),
            hotkey_to_master: Hotkey::default(),
            hotkey_lock: Hotkey::default(),
            hotkey_task_manager: Hotkey::default(),
            hotkey_toggle_edges: Hotkey::default(),
            idle_return_secs: 0,
            forward_synthetic: false,
            hotkey_cursor: HotkeyCursor::Center,
            cursor_ripple: false,
            hide_cursor_away: false,
            remember_edge_choice: false,
            edges_off: false,
            pause_in_remote_desktop: true,
            mirror_input: MirrorInput::Both,
            mirror_absolute: true,
            mirror_primary_only: false,
            mirror_only_on_primary: false,
            mirror_sync_cursor: true,
            hotkey_mirror: Hotkey::default(),
            macros: Vec::new(),
            macros_enabled: true,
            bindings: Vec::new(),
            bindings_enabled: true,
            start_connected: true,
            check_updates: true,
            slave_speed: 100,
            access_mode: AccessMode::Anyone,
            allowed_slaves: String::new(),
            access_network: "192.168.1.0".into(),
            access_mask: "255.255.255.0".into(),
            run_as_admin: false,
            keep_awake: true,
            on_remote_shutdown: ShutdownAction::Shutdown,
            admin_only_settings: false,
            clipboard: true,
            clipboard_text: true,
            clipboard_images: true,
            clipboard_files: true,
            file_copy_limit_mb: 2048,
            sync_lock: true,
            start_with_windows: false,
            start_minimized: false,
            theme: Theme::System,
            device_id: random_device_id(),
            device_name: String::new(),
            paired: None,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("InSwitch").join("config.toml")
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if !path.exists() {
            let cfg = Config::default();
            cfg.save(path)?;
            return Ok(cfg);
        }
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        if !text.contains("access_mode") && !cfg.allowed_slaves.trim().is_empty() {
            // Before access modes existed a non-empty list restricted access.
            cfg.access_mode = AccessMode::Listed;
        }
        if cfg.pairing_code.trim().len() < 6 {
            cfg.pairing_code = random_code();
        }
        if cfg.device_id.trim().is_empty() {
            cfg.device_id = random_device_id();
        }
        cfg.normalise();
        Ok(cfg)
    }

    pub fn display_name(&self) -> String {
        if self.device_name.trim().is_empty() {
            computer_name()
        } else {
            self.device_name.trim().to_string()
        }
    }

    /// Secret used by the session handshake: the paired key, or the typed code.
    pub fn session_secret(&self) -> String {
        match &self.paired {
            Some(peer) => format!("paired:{}", peer.key),
            None => self.pairing_code.clone(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    pub fn normalise(&mut self) {
        self.pairing_code = self
            .pairing_code
            .chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .collect();
        if self.listen_port == 0 {
            self.listen_port = DEFAULT_PORT;
        }
        self.peer = self.peer.trim().to_string();
        self.monitor = self.monitor.trim().to_string();
        self.device_name = self.device_name.trim().chars().take(40).collect();
        self.transition_delay_ms = self.transition_delay_ms.clamp(50, 3000);
        self.corner_dead_zone = self.corner_dead_zone.min(400);
        self.slave_speed = self.slave_speed.clamp(25, 400);
        self.allowed_slaves = self
            .allowed_slaves
            .split([',', ';', ' ', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
    }

    pub fn validate(&self) -> Result<()> {
        if self.pairing_code.len() < 6 {
            bail!("pairing code must contain at least 6 characters");
        }
        if self.listen_port < 1024 {
            bail!("port must be 1024 or higher");
        }
        if self.role == Role::Slave && self.paired.is_none() && self.peer_addr().is_none() {
            bail!("slave needs a valid master address, for example 192.168.1.20:45873");
        }
        for item in self.allowed_list_raw() {
            let name_ok = item
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
            if item.parse::<IpAddr>().is_err() && !name_ok {
                bail!("\"{item}\" is not a computer name or IP address");
            }
        }
        if self.access_mode == AccessMode::Listed && self.allowed_list_raw().next().is_none() {
            bail!("add at least one computer to the allowed list, or choose another access option");
        }
        if self.access_mode == AccessMode::Subnet && self.subnet().is_none() {
            bail!("the network and mask must be IPv4 addresses, for example 192.168.1.0 and 255.255.255.0");
        }
        let shortcuts = [
            ("switch to slave", self.hotkey_to_slave),
            ("return to master", self.hotkey_to_master),
            ("lock", self.hotkey_lock),
            ("Task Manager", self.hotkey_task_manager),
            ("edge switching", self.hotkey_toggle_edges),
            ("mirroring", self.hotkey_mirror),
        ];
        for (i, (name, hk)) in shortcuts.iter().enumerate() {
            if hk.enabled() && !(hk.ctrl || hk.alt || hk.win) {
                bail!("the {name} shortcut needs Ctrl, Alt or Win");
            }
            if hk.enabled() && hk.ctrl && hk.alt && !hk.shift && !hk.win && hk.key == 0x1B {
                bail!("Ctrl + Alt + Esc is the emergency release");
            }
            for (other, hk2) in &shortcuts[i + 1..] {
                if hk.enabled() && hk == hk2 {
                    bail!("the {name} and {other} shortcuts must be different");
                }
            }
        }
        let fixed: Vec<Hotkey> = shortcuts.iter().map(|(_, hk)| *hk).filter(|hk| hk.enabled()).collect();
        let mut triggers: Vec<(String, Hotkey)> = Vec::new();
        for m in &self.macros {
            if m.hotkey.enabled() {
                triggers.push((format!("macro \"{}\"", m.name), m.hotkey));
            }
        }
        for b in &self.bindings {
            if b.trigger.enabled() {
                triggers.push((format!("binding {}", b.trigger.label()), b.trigger));
            }
        }
        for (i, (name, hk)) in triggers.iter().enumerate() {
            if fixed.contains(hk) {
                bail!("the {name} uses the same keys as a shortcut on the Shortcuts page");
            }
            if triggers[i + 1..].iter().any(|(_, other)| other == hk) {
                bail!("the {name} uses the same keys as another macro or binding");
            }
        }
        Ok(())
    }

    fn allowed_list_raw(&self) -> impl Iterator<Item = &str> {
        self.allowed_slaves
            .split([',', ';', ' ', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn subnet(&self) -> Option<(u32, u32)> {
        let network: std::net::Ipv4Addr = self.access_network.trim().parse().ok()?;
        let mask: std::net::Ipv4Addr = self.access_mask.trim().parse().ok()?;
        Some((u32::from(network), u32::from(mask)))
    }

    /// Whether a computer at `ip`, known by `name` when discovery or pairing
    /// told us, may connect to or pair with this PC.
    pub fn allows(&self, ip: IpAddr, name: Option<&str>) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
            v4 => v4,
        };
        match self.access_mode {
            AccessMode::Anyone => true,
            AccessMode::Nobody => false,
            AccessMode::Listed => self.allowed_list_raw().any(|item| {
                if let Ok(allowed) = item.parse::<IpAddr>() {
                    return allowed == ip;
                }
                name.map(|n| {
                    let short = n.split('.').next().unwrap_or(n);
                    let item_short = item.split('.').next().unwrap_or(item);
                    short.eq_ignore_ascii_case(item_short)
                })
                .unwrap_or(false)
            }),
            AccessMode::Subnet => match (ip, self.subnet()) {
                (IpAddr::V4(v4), Some((network, mask))) => u32::from(v4) & mask == network & mask,
                _ => false,
            },
        }
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        let peer = self.peer.trim();
        if peer.is_empty() {
            return None;
        }
        let with_port = if peer
            .rsplit(':')
            .next()
            .and_then(|p| p.parse::<u16>().ok())
            .is_some()
            && !peer.ends_with(']')
        {
            peer.to_string()
        } else {
            format!("{peer}:{}", self.listen_port)
        };
        with_port.to_socket_addrs().ok()?.next()
    }
}

pub fn random_code() -> String {
    // 16 hex chars, displayed as four groups. Easy to type, much stronger than a
    // six digit PIN. The code is a pre-shared key, not a password database entry.
    let a = rand::random::<u32>();
    let b = rand::random::<u32>();
    format!("{a:08X}{b:08X}")
}

pub fn pretty_code(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + code.len() / 4);
    for (i, c) in code.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_defaults_to_listen_port() {
        let mut c = Config::default();
        c.peer = "127.0.0.1".into();
        assert_eq!(c.peer_addr().unwrap().port(), DEFAULT_PORT);
        c.peer = "127.0.0.1:9000".into();
        assert_eq!(c.peer_addr().unwrap().port(), 9000);
    }

    #[test]
    fn code_is_normalised() {
        let mut c = Config::default();
        c.pairing_code = " AB CD EF 12 ".into();
        c.normalise();
        assert_eq!(c.pairing_code, "ABCDEF12");
    }

    #[test]
    fn old_config_files_still_load() {
        let text = r#"
role = "slave"
listen_port = 45873
peer = "10.0.0.2"
pairing_code = "ABCDEF123456"
edge = "left"
clipboard = false
start_with_windows = false
start_minimized = true
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.role, Role::Slave);
        assert_eq!(cfg.edge, Edge::Left);
        assert!(!cfg.clipboard);
        assert_eq!(cfg.slave_speed, 100);
        assert_eq!(cfg.transition_mode, TransitionMode::Immediate);
        assert!(cfg.monitor.is_empty());
    }

    #[test]
    fn allowed_slaves_are_validated() {
        let mut c = Config::default();
        c.allowed_slaves = "192.168.1.5;  10.0.0.7".into();
        c.normalise();
        assert_eq!(c.allowed_slaves, "192.168.1.5, 10.0.0.7");
        assert!(c.allows("10.0.0.7".parse().unwrap(), None));
        assert!(c.validate().is_ok());
        c.allowed_slaves = "printer".into();
        assert!(c.validate().is_ok());
        c.allowed_slaves = "bad name!".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn access_control_modes() {
        let ip: IpAddr = "192.168.1.9".parse().unwrap();
        let mut c = Config::default();
        assert!(c.allows(ip, None));
        c.access_mode = AccessMode::Nobody;
        assert!(!c.allows(ip, Some("tb-supplies")));
        c.access_mode = AccessMode::Listed;
        c.allowed_slaves = "TB-SUPPLIES, 10.0.0.7".into();
        assert!(c.allows(ip, Some("tb-supplies")));
        assert!(c.allows(ip, Some("tb-supplies.local")));
        assert!(!c.allows(ip, Some("other")));
        assert!(!c.allows(ip, None));
        assert!(c.allows("10.0.0.7".parse().unwrap(), None));
        c.access_mode = AccessMode::Subnet;
        assert!(c.allows(ip, None));
        assert!(!c.allows("192.168.2.9".parse().unwrap(), None));
        c.access_mask = "nonsense".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn bindings_expand_to_balanced_keys() {
        let keys = expand_hotkey(Hotkey::new(true, false, true, 0x27));
        let order: Vec<(u16, bool)> = keys.iter().map(|k| (k.vk, k.down)).collect();
        assert_eq!(
            order,
            vec![(0x11, true), (0x10, true), (0x27, true), (0x27, false), (0x10, false), (0x11, false)]
        );
        assert!(keys.iter().find(|k| k.vk == 0x27).unwrap().extended);
    }

    #[test]
    fn macro_shortcuts_must_not_clash() {
        let mut c = Config::default();
        c.hotkey_to_slave = Hotkey::new(true, true, false, 0x27);
        c.bindings.push(Binding {
            trigger: Hotkey::new(true, true, false, 0x27),
            target: KeyTarget::Active,
            output: Hotkey::new(true, false, false, 0x43),
        });
        assert!(c.validate().is_err());
        c.bindings[0].trigger = Hotkey::new(true, true, false, 0x42);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn hotkeys_need_a_modifier() {
        let mut c = Config::default();
        c.hotkey_to_slave = Hotkey::new(false, false, true, 0x70);
        assert!(c.validate().is_err());
        c.hotkey_to_slave = Hotkey::new(true, true, false, 0x27);
        assert!(c.validate().is_ok());
        assert_eq!(c.hotkey_to_slave.label(), "Ctrl + Alt + Right arrow");
        assert_eq!(c.hotkey_to_slave.packed(), 0x27 | 1 << 8 | 1 << 9);
    }
}
