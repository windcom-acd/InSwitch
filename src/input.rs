use crate::config::{Config, HotkeyCursor, KeyTarget, MacroKey, Role, TransitionMode};
use crate::layout::{Layout, SlaveStep};
use crate::proto::Msg;
use crate::state::Shared;
use crossbeam_channel::{bounded, Sender};
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering,
};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, GetSystemMetrics, PostMessageW, PostQuitMessage, PostThreadMessageW,
    RegisterClassW, SetCursorPos, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    WM_XBUTTONUP, WNDCLASSW, WS_POPUP,
};

const ROLE_MASTER: u8 = 1;
const ROLE_SLAVE: u8 = 2;
const WM_APP_QUIT: u32 = 0x8000 + 42;
const WM_APP_REHOOK: u32 = 0x8000 + 43;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LSHIFT: u32 = 0xA0;
const VK_RSHIFT: u32 = 0xA1;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;
/// Two edge touches closer together than this count as a double tap.
const DOUBLE_TAP_MS: u64 = 500;
/// Distance from the edge the pointer must move back before a second tap counts.
const EDGE_LEAVE_PX: i32 = 8;
/// After the pointer arrives on the slave it cannot go back for this long.
const ENTRY_GRACE_MS: u64 = 250;

#[derive(Debug)]
enum HookEvent {
    Key {
        vk: u32,
        scan: u32,
        flags: u32,
        down: bool,
    },
    Button {
        button: u8,
        down: bool,
    },
    Wheel {
        delta: i32,
        horizontal: bool,
    },
    RawMove {
        dx: i32,
        dy: i32,
    },
    /// Control moves to the slave, with its pointer here (None: the middle
    /// of its main monitor).
    Enter {
        pos: Option<(i32, i32)>,
    },
    Emergency,
    /// Lock shortcut: locks the PC being controlled.
    Lock,
    /// Ctrl+Alt+Del shortcut while controlling the slave.
    TaskManager,
    /// Edge-switching shortcut; true when switching is now off.
    EdgesToggled(bool),
    /// A macro or key binding shortcut (index into the hook's actions).
    Play(usize),
    /// Mirroring shortcut.
    ToggleMirror,
    /// Mirrored pointer position for the slave, 0..=65535 per axis.
    MirrorAbs {
        x: u16,
        y: u16,
    },
    /// The local mouse moved while the pointer was hidden.
    ShowCursor,
    /// "Return to master" shortcut.
    ReturnHome,
}

struct HookState {
    tx: Sender<HookEvent>,
    role: AtomicU8,
    remote: AtomicBool,
    switching: AtomicBool,
    connected: AtomicBool,
    injecting: AtomicBool,
    /// Whole virtual desktop.
    virt: [AtomicI32; 4],
    /// Master monitor the pointer last left from; the cursor is parked in
    /// its middle while the slave is controlled.
    zone: [AtomicI32; 4],
    /// How the two desktops touch. Set from the config on the master and by
    /// the master's Layout message on the slave.
    layout: RwLock<Option<Layout>>,
    suppress_until: AtomicU64,

    // Transition options
    mode: AtomicU8,
    delay_ms: AtomicU32,
    corner: AtomicI32,
    block_buttons: AtomicBool,
    modifier: AtomicU8,
    block_fullscreen: AtomicBool,
    edge_since: AtomicU64,
    tap_time: AtomicU64,
    at_edge: AtomicBool,

    // Shortcuts
    hotkey_slave: AtomicU32,
    hotkey_master: AtomicU32,
    hotkey_lock: AtomicU32,
    hotkey_taskmgr: AtomicU32,
    hotkey_edges: AtomicU32,
    /// Switching at the screen edge is turned off by its shortcut.
    edges_off: AtomicBool,
    /// Forward input injected by other software.
    forward_synthetic: AtomicBool,
    /// Seconds without input before control returns to the master (0: off).
    idle_secs: AtomicU32,
    hotkey_mirror: AtomicU32,
    /// Shortcut switches put the slave's pointer where it was last.
    hotkey_resume: AtomicBool,
    ripple: AtomicBool,
    hide_cursor: AtomicBool,
    remember_edges: AtomicBool,
    /// Pause switching while this PC is used through Remote Desktop.
    rdp_pause: AtomicBool,
    in_rdp: AtomicBool,

    // Mirroring
    /// Master: input is copied to the slave while staying local.
    mirroring: AtomicBool,
    mirror_keys: AtomicBool,
    mirror_mouse: AtomicBool,
    mirror_abs: AtomicBool,
    mirror_on_primary: AtomicBool,
    mirror_last: [AtomicI32; 2],
    /// Slave: input from the master is mirrored; local input still works.
    slave_mirror: AtomicBool,
    slave_mirror_primary: AtomicBool,

    // Macros and bindings
    recording: AtomicBool,
    triggers: RwLock<Vec<(u32, usize)>>,
    actions: RwLock<Vec<(KeyTarget, Vec<MacroKey>)>>,
    /// Key whose release must be swallowed because its press was a shortcut.
    swallow_up: AtomicU32,

    /// Slave pointer speed in percent.
    speed: AtomicU32,
    /// Slave pointer position as last injected, and when.
    slave_x: AtomicI32,
    slave_y: AtomicI32,
    slave_last_move: AtomicU64,
    /// When the master last took control of this slave.
    inject_since: AtomicU64,

    // Physical modifier state
    ctrl: AtomicBool,
    alt: AtomicBool,
    shift: AtomicBool,
    win: AtomicBool,
    /// Keys and buttons held down locally. Their releases stay local even after
    /// control moves to the slave, so nothing is left stuck on the master.
    local_keys: [AtomicU64; 4],
    local_buttons: AtomicU32,

    hwnd: AtomicUsize,
    thread_id: AtomicU32,
}

static HOOK: OnceLock<HookState> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
struct KeyPress {
    vk: u16,
    scan: u16,
    extended: bool,
}

static PRESSED_KEYS: Mutex<Vec<KeyPress>> = Mutex::new(Vec::new());
static PRESSED_BUTTONS: AtomicU32 = AtomicU32::new(0);
static SPEED_REMAINDER: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

fn atomic4() -> [AtomicI32; 4] {
    [
        AtomicI32::new(0),
        AtomicI32::new(0),
        AtomicI32::new(0),
        AtomicI32::new(0),
    ]
}

pub fn start(shared: Arc<Shared>) {
    if HOOK.get().is_some() {
        return;
    }
    let (tx, rx) = bounded::<HookEvent>(8192);
    let cfg = shared.config.read().unwrap().clone();
    let state = HookState {
        tx,
        role: AtomicU8::new(0),
        remote: AtomicBool::new(false),
        switching: AtomicBool::new(false),
        connected: AtomicBool::new(false),
        injecting: AtomicBool::new(false),
        virt: atomic4(),
        zone: atomic4(),
        layout: RwLock::new(None),
        suppress_until: AtomicU64::new(0),
        mode: AtomicU8::new(0),
        delay_ms: AtomicU32::new(0),
        corner: AtomicI32::new(0),
        block_buttons: AtomicBool::new(true),
        modifier: AtomicU8::new(0),
        block_fullscreen: AtomicBool::new(false),
        edge_since: AtomicU64::new(0),
        tap_time: AtomicU64::new(0),
        at_edge: AtomicBool::new(false),
        hotkey_slave: AtomicU32::new(0),
        hotkey_master: AtomicU32::new(0),
        hotkey_lock: AtomicU32::new(0),
        hotkey_taskmgr: AtomicU32::new(0),
        hotkey_edges: AtomicU32::new(0),
        edges_off: AtomicBool::new(false),
        forward_synthetic: AtomicBool::new(false),
        idle_secs: AtomicU32::new(0),
        hotkey_mirror: AtomicU32::new(0),
        hotkey_resume: AtomicBool::new(false),
        ripple: AtomicBool::new(false),
        hide_cursor: AtomicBool::new(false),
        remember_edges: AtomicBool::new(false),
        rdp_pause: AtomicBool::new(true),
        in_rdp: AtomicBool::new(false),
        mirroring: AtomicBool::new(false),
        mirror_keys: AtomicBool::new(true),
        mirror_mouse: AtomicBool::new(true),
        mirror_abs: AtomicBool::new(true),
        mirror_on_primary: AtomicBool::new(false),
        mirror_last: [AtomicI32::new(0), AtomicI32::new(0)],
        slave_mirror: AtomicBool::new(false),
        slave_mirror_primary: AtomicBool::new(false),
        recording: AtomicBool::new(false),
        triggers: RwLock::new(Vec::new()),
        actions: RwLock::new(Vec::new()),
        swallow_up: AtomicU32::new(0),
        speed: AtomicU32::new(100),
        slave_x: AtomicI32::new(0),
        slave_y: AtomicI32::new(0),
        slave_last_move: AtomicU64::new(0),
        inject_since: AtomicU64::new(0),
        ctrl: AtomicBool::new(false),
        alt: AtomicBool::new(false),
        shift: AtomicBool::new(false),
        win: AtomicBool::new(false),
        local_keys: [
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
        ],
        local_buttons: AtomicU32::new(0),
        hwnd: AtomicUsize::new(0),
        thread_id: AtomicU32::new(0),
    };
    let _ = HOOK.set(state);
    apply_config(&cfg);

    let processor_shared = shared.clone();
    thread::spawn(move || processor(rx, processor_shared));

    thread::spawn(move || hook_thread(shared));
}

fn role_byte(role: Role) -> u8 {
    match role {
        Role::Master => ROLE_MASTER,
        Role::Slave => ROLE_SLAVE,
    }
}

pub fn apply_config(cfg: &Config) {
    if let Some(hook) = HOOK.get() {
        hook.role.store(role_byte(cfg.role), Ordering::SeqCst);
        hook.mode
            .store(cfg.transition_mode.as_u8(), Ordering::SeqCst);
        hook.delay_ms
            .store(cfg.transition_delay_ms, Ordering::SeqCst);
        hook.corner
            .store(cfg.corner_dead_zone as i32, Ordering::SeqCst);
        hook.block_buttons
            .store(cfg.block_while_button_down, Ordering::SeqCst);
        hook.modifier
            .store(cfg.require_modifier.as_u8(), Ordering::SeqCst);
        hook.block_fullscreen
            .store(cfg.block_when_fullscreen, Ordering::SeqCst);
        hook.hotkey_slave
            .store(cfg.hotkey_to_slave.packed(), Ordering::SeqCst);
        hook.hotkey_master
            .store(cfg.hotkey_to_master.packed(), Ordering::SeqCst);
        hook.hotkey_lock
            .store(cfg.hotkey_lock.packed(), Ordering::SeqCst);
        hook.hotkey_taskmgr
            .store(cfg.hotkey_task_manager.packed(), Ordering::SeqCst);
        hook.hotkey_edges
            .store(cfg.hotkey_toggle_edges.packed(), Ordering::SeqCst);
        hook.forward_synthetic
            .store(cfg.forward_synthetic, Ordering::SeqCst);
        hook.idle_secs.store(cfg.idle_return_secs, Ordering::SeqCst);
        hook.hotkey_mirror
            .store(cfg.hotkey_mirror.packed(), Ordering::SeqCst);
        hook.hotkey_resume
            .store(cfg.hotkey_cursor == HotkeyCursor::Last, Ordering::SeqCst);
        hook.ripple.store(cfg.cursor_ripple, Ordering::SeqCst);
        hook.hide_cursor.store(cfg.hide_cursor_away, Ordering::SeqCst);
        if !cfg.hide_cursor_away {
            crate::platform::set_cursors_hidden(false);
        }
        hook.remember_edges
            .store(cfg.remember_edge_choice, Ordering::SeqCst);
        if cfg.remember_edge_choice {
            hook.edges_off.store(cfg.edges_off, Ordering::SeqCst);
        }
        hook.rdp_pause
            .store(cfg.pause_in_remote_desktop, Ordering::SeqCst);
        hook.mirror_keys
            .store(cfg.mirror_input.keyboard(), Ordering::SeqCst);
        hook.mirror_mouse
            .store(cfg.mirror_input.mouse(), Ordering::SeqCst);
        hook.mirror_abs.store(cfg.mirror_absolute, Ordering::SeqCst);
        hook.mirror_on_primary
            .store(cfg.mirror_only_on_primary, Ordering::SeqCst);
        let mut triggers = Vec::new();
        let mut actions = Vec::new();
        if cfg.macros_enabled {
            for m in &cfg.macros {
                if m.hotkey.enabled() && !m.keys.is_empty() {
                    triggers.push((m.hotkey.packed(), actions.len()));
                    actions.push((m.target, m.keys.clone()));
                }
            }
        }
        if cfg.bindings_enabled {
            for b in &cfg.bindings {
                if b.trigger.enabled() && b.output.enabled() {
                    triggers.push((b.trigger.packed(), actions.len()));
                    actions.push((b.target, crate::config::expand_hotkey(b.output)));
                }
            }
        }
        *hook.actions.write().unwrap() = actions;
        *hook.triggers.write().unwrap() = triggers;
        hook.speed.store(cfg.slave_speed, Ordering::SeqCst);
        hook.edge_since.store(0, Ordering::SeqCst);
        hook.tap_time.store(0, Ordering::SeqCst);
        if cfg.role == Role::Master {
            set_layout(Some(crate::layout::for_master(
                cfg,
                crate::monitors::screens(),
            )));
        }
    }
    refresh_screen();
}

pub fn set_layout(layout: Option<Layout>) {
    if let Some(hook) = HOOK.get() {
        *hook.layout.write().unwrap() = layout;
    }
}

static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);

/// True once after the monitor arrangement of this PC changed.
pub fn take_display_changed() -> bool {
    DISPLAY_CHANGED.swap(false, Ordering::SeqCst)
}

pub fn set_connected(connected: bool) {
    if let Some(hook) = HOOK.get() {
        if connected {
            // A pointer left resting at the edge must not switch the moment
            // the slave (re)connects.
            hook.suppress_until.store(now_ms() + 1500, Ordering::SeqCst);
        }
        hook.connected.store(connected, Ordering::SeqCst);
    }
}

/// Re-reads the desktop size.
fn refresh_screen() {
    let Some(hook) = HOOK.get() else {
        return;
    };
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    let virt = (left, top, left + width.max(1), top + height.max(1));
    for (slot, value) in hook.virt.iter().zip([virt.0, virt.1, virt.2, virt.3]) {
        slot.store(value, Ordering::Relaxed);
    }
    if load_rect(&hook.zone) == (0, 0, 0, 0) {
        let main = crate::monitors::screens()
            .into_iter()
            .find(|m| m.primary)
            .map(|m| (m.left, m.top, m.right, m.bottom))
            .unwrap_or(virt);
        set_zone(main);
    }
}

fn set_zone(zone: (i32, i32, i32, i32)) {
    if let Some(hook) = HOOK.get() {
        for (slot, value) in hook.zone.iter().zip([zone.0, zone.1, zone.2, zone.3]) {
            slot.store(value, Ordering::Relaxed);
        }
    }
}

fn load_rect(slots: &[AtomicI32; 4]) -> (i32, i32, i32, i32) {
    (
        slots[0].load(Ordering::Relaxed),
        slots[1].load(Ordering::Relaxed),
        slots[2].load(Ordering::Relaxed),
        slots[3].load(Ordering::Relaxed),
    )
}

fn zone_rect() -> (i32, i32, i32, i32) {
    HOOK.get()
        .map(|h| load_rect(&h.zone))
        .unwrap_or((0, 0, 1920, 1080))
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn is_master_remote() -> bool {
    HOOK.get()
        .map(|h| h.role.load(Ordering::Relaxed) == ROLE_MASTER && h.remote.load(Ordering::Relaxed))
        .unwrap_or(false)
}

fn is_slave_injecting() -> bool {
    HOOK.get()
        .map(|h| {
            h.role.load(Ordering::Relaxed) == ROLE_SLAVE
                && h.injecting.load(Ordering::Relaxed)
                && !h.slave_mirror.load(Ordering::Relaxed)
        })
        .unwrap_or(false)
}

/// True while this slave is accepting injected input. Used to drop messages
/// that arrive after control has already been returned.
pub fn is_injecting() -> bool {
    HOOK.get()
        .map(|h| h.injecting.load(Ordering::SeqCst))
        .unwrap_or(false)
}

fn set_local_key(hook: &HookState, vk: u32, down: bool) {
    let vk = (vk & 0xFF) as usize;
    let bit = 1u64 << (vk % 64);
    if down {
        hook.local_keys[vk / 64].fetch_or(bit, Ordering::Relaxed);
    } else {
        hook.local_keys[vk / 64].fetch_and(!bit, Ordering::Relaxed);
    }
}

fn is_local_key(hook: &HookState, vk: u32) -> bool {
    let vk = (vk & 0xFF) as usize;
    hook.local_keys[vk / 64].load(Ordering::Relaxed) & (1u64 << (vk % 64)) != 0
}

fn current_combo(hook: &HookState, vk: u32) -> u32 {
    (vk & 0xFF)
        | (hook.ctrl.load(Ordering::Relaxed) as u32) << 8
        | (hook.alt.load(Ordering::Relaxed) as u32) << 9
        | (hook.shift.load(Ordering::Relaxed) as u32) << 10
        | (hook.win.load(Ordering::Relaxed) as u32) << 11
}

fn processor(rx: crossbeam_channel::Receiver<HookEvent>, shared: Arc<Shared>) {
    crate::platform::boost_current_thread(false);
    let mut last_refresh = std::time::Instant::now();
    let mut last_input = std::time::Instant::now();
    loop {
        let event = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(event) => event,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                let idle = HOOK.get().map(|h| h.idle_secs.load(Ordering::Relaxed)).unwrap_or(0);
                if idle > 0
                    && is_master_remote()
                    && last_input.elapsed() >= Duration::from_secs(idle as u64)
                {
                    shared.log(format!("Returned to master after {idle} s without input"));
                    let _ = shared.net.send(Msg::ReleaseAll);
                    release_remote(&shared, None, false);
                    let (l, t, r, b) = zone_rect();
                    unsafe {
                        let _ = SetCursorPos((l + r) / 2, (t + b) / 2);
                    }
                }
                continue;
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        if matches!(
            event,
            HookEvent::Key { .. }
                | HookEvent::Button { .. }
                | HookEvent::Wheel { .. }
                | HookEvent::RawMove { .. }
                | HookEvent::Enter { .. }
        ) {
            last_input = std::time::Instant::now();
        }
        if last_refresh.elapsed() > Duration::from_secs(3) {
            refresh_screen();
            last_refresh = std::time::Instant::now();
        }
        match event {
            HookEvent::Key {
                vk,
                scan,
                flags,
                down,
            } => {
                if is_master_remote() || is_mirroring() {
                    shared.net.send(Msg::Key {
                        vk,
                        scan,
                        flags,
                        down,
                    });
                }
            }
            HookEvent::Button { button, down } => {
                if is_master_remote() || is_mirroring() {
                    shared.net.send(Msg::MouseButton { button, down });
                }
            }
            HookEvent::Wheel { delta, horizontal } => {
                if is_master_remote() || is_mirroring() {
                    shared.net.send(Msg::Wheel { delta, horizontal });
                }
            }
            HookEvent::RawMove { dx, dy } => {
                if is_master_remote() || is_mirroring() {
                    shared.net.send(Msg::MouseMoveRel { dx, dy });
                }
            }
            HookEvent::Enter { pos } => {
                if is_mirroring() {
                    set_mirroring(&shared, false);
                }
                let resume = pos.is_none()
                    && HOOK
                        .get()
                        .map(|h| h.hotkey_resume.load(Ordering::Relaxed))
                        .unwrap_or(false);
                if shared.net.send(Msg::Enter { pos, resume }) {
                    if HOOK.get().map(|h| h.hide_cursor.load(Ordering::Relaxed)).unwrap_or(false) {
                        crate::platform::set_cursors_hidden(true);
                    }
                    if let Some(h) = HOOK.get() {
                        h.switching.store(false, Ordering::SeqCst);
                    }
                    // Park the master's cursor in the middle of the monitor so
                    // motion in every direction can be measured, even towards
                    // the edge it just crossed.
                    park_master_cursor();
                    shared.log(match pos {
                        Some((x, y)) => format!("Switched to slave (pointer enters at {x}, {y})"),
                        None => "Switched to slave (shortcut)".to_string(),
                    });
                    shared.set_forwarding(true);
                    shared.set_message("Controlling slave");
                } else {
                    shared.log("Cannot forward input: peer is not connected");
                    release_remote(&shared, None, true);
                }
            }
            HookEvent::Emergency => {
                if is_mirroring() {
                    set_mirroring(&shared, false);
                }
                crate::platform::set_cursors_hidden(false);
                if is_master_remote() {
                    shared.log("Emergency release (Ctrl+Alt+Esc)");
                    let _ = shared.net.send(Msg::ReleaseAll);
                    release_remote(&shared, None, false);
                    park_master_cursor();
                } else if is_slave_injecting() {
                    shared.log("Emergency release on slave (Ctrl+Alt+Esc)");
                    send_slave_leave(&shared, None);
                }
            }
            HookEvent::Lock => {
                if is_master_remote() {
                    shared.log("Locking the slave (shortcut)");
                    let _ = shared.net.send(Msg::ReleaseAll);
                    let _ = shared.net.send(Msg::Lock);
                } else {
                    shared.log("Locking this PC (shortcut)");
                    crate::platform::lock_workstation();
                }
            }
            HookEvent::TaskManager => {
                if is_master_remote() {
                    let _ = shared.net.send(Msg::ReleaseAll);
                    let _ = shared.net.send(Msg::TaskManager);
                }
            }
            HookEvent::Play(index) => {
                play_action(&shared, index);
            }
            HookEvent::ToggleMirror => {
                set_mirroring(&shared, !is_mirroring());
            }
            HookEvent::MirrorAbs { x, y } => {
                if is_mirroring() {
                    shared.net.send(Msg::MirrorMove { x, y });
                }
            }
            HookEvent::ShowCursor => {
                crate::platform::set_cursors_hidden(false);
            }
            HookEvent::EdgesToggled(off) => {
                if HOOK.get().map(|h| h.remember_edges.load(Ordering::Relaxed)).unwrap_or(false) {
                    let saved = {
                        let mut cfg = shared.config.write().unwrap();
                        cfg.edges_off = off;
                        cfg.save(&shared.config_path)
                    };
                    if let Err(err) = saved {
                        shared.log(format!("Could not save the edge-switching choice: {err:#}"));
                    }
                    shared.config_gen.fetch_add(1, Ordering::SeqCst);
                }
                shared.log(if off {
                    "Switching at the screen edge turned off (shortcut)"
                } else {
                    "Switching at the screen edge turned on (shortcut)"
                });
            }
            HookEvent::ReturnHome => {
                if is_master_remote() {
                    shared.log("Returned to master (shortcut)");
                    let _ = shared.net.send(Msg::ReleaseAll);
                    release_remote(&shared, None, false);
                    let (l, t, r, b) = zone_rect();
                    unsafe {
                        let _ = SetCursorPos((l + r) / 2, (t + b) / 2);
                    }
                }
            }
        }
    }
}

fn hook_thread(shared: Arc<Shared>) {
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = crate::platform::wide("InSwitchRawInput");
        let title = crate::platform::wide("InSwitch input");
        let mut wc: WNDCLASSW = zeroed();
        wc.style = 0;
        wc.lpfnWndProc = Some(raw_wndproc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class_name.as_ptr();
        if RegisterClassW(&wc) == 0 {
            shared.log("Failed to register raw-input window class");
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            shared.log("Failed to create raw-input window");
            return;
        }
        if let Some(hook) = HOOK.get() {
            hook.hwnd.store(hwnd as usize, Ordering::SeqCst);
            hook.thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
        }

        // Windows silently removes a low-level hook whose thread answers
        // too slowly, so this thread must never be starved.
        crate::platform::boost_current_thread(true);
        if install_hooks() {
            shared.log("Input hooks active (Ctrl+Alt+Esc releases control)");
        } else {
            shared.log("Failed to install low-level input hooks");
        }
        let watchdog_shared = shared.clone();
        thread::spawn(move || hook_watchdog(watchdog_shared));

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        remove_hooks();
        if !hwnd.is_null() {
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub fn shutdown() {
    crate::platform::set_cursors_hidden(false);
    if let Some(hook) = HOOK.get() {
        let id = hook.thread_id.load(Ordering::SeqCst);
        let hwnd = hook.hwnd.load(Ordering::SeqCst);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(hwnd as _, WM_APP_QUIT, 0, 0);
            }
        } else if id != 0 {
            unsafe {
                let _ = PostThreadMessageW(id, WM_APP_QUIT, 0, 0);
            }
        }
    }
}

static KEYBOARD_HOOK: AtomicUsize = AtomicUsize::new(0);
static MOUSE_HOOK: AtomicUsize = AtomicUsize::new(0);
/// When the mouse hook last ran, to notice when Windows has dropped it.
static LAST_MOUSE_HOOK: AtomicU64 = AtomicU64::new(0);

/// Installs both hooks on the calling thread, which must pump messages.
fn install_hooks() -> bool {
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinstance, 0);
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinstance, 0);
        KEYBOARD_HOOK.store(keyboard as usize, Ordering::SeqCst);
        MOUSE_HOOK.store(mouse as usize, Ordering::SeqCst);
        LAST_MOUSE_HOOK.store(now_ms(), Ordering::SeqCst);
        !keyboard.is_null() && !mouse.is_null()
    }
}

fn remove_hooks() {
    for slot in [&KEYBOARD_HOOK, &MOUSE_HOOK] {
        let hook = slot.swap(0, Ordering::SeqCst);
        if hook != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(hook as _);
            }
        }
    }
}

/// Remembers (and logs once) that an app running as administrator is
/// blocking input, so the settings window can offer to restart elevated.
pub fn note_blocked_app(shared: &Shared, name: &str) {
    let mut blocked = shared.blocked_app.lock().unwrap();
    let repeat = blocked
        .as_ref()
        .map(|(n, at)| n == name && at.elapsed() < Duration::from_secs(60))
        .unwrap_or(false);
    *blocked = Some((name.to_string(), std::time::Instant::now()));
    drop(blocked);
    if !repeat {
        shared.log(format!(
            "{name} runs as administrator: Windows blocks InSwitch from seeing or sending \
             mouse and keyboard input there. Turn on \"Run as administrator\" on the Security page."
        ));
    }
}

/// Slave: checks whether the app under the pointer would swallow injected
/// input because it runs as administrator.
pub fn check_blocked_target(shared: &Shared) {
    let mut cur = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cur) } == 0 {
        return;
    }
    if let Some(owner) = crate::platform::window_owner_at(cur.x, cur.y) {
        if owner.outranks_us {
            note_blocked_app(shared, &owner.name);
        }
    }
}

/// Windows drops low-level hooks without telling the application when they
/// respond too slowly (for example while the system is busy or the app was
/// throttled in the background). The pointer then moves without the hook
/// seeing it; when that happens, install the hooks again.
fn hook_watchdog(shared: Arc<Shared>) {
    let mut last = POINT { x: 0, y: 0 };
    let mut strikes = 0;
    while !shared.exit.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(500));
        if let Some(hook) = HOOK.get() {
            const SM_REMOTESESSION: i32 = 0x1000;
            let rdp = hook.rdp_pause.load(Ordering::Relaxed)
                && unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
            if hook.in_rdp.swap(rdp, Ordering::Relaxed) != rdp {
                shared.log(if rdp {
                    "Remote Desktop is active: switching paused"
                } else {
                    "Remote Desktop ended: switching resumed"
                });
            }
        }
        let mut cur = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut cur) } == 0 {
            continue;
        }
        let moved = cur.x != last.x || cur.y != last.y;
        last = cur;
        let silent = now_ms().saturating_sub(LAST_MOUSE_HOOK.load(Ordering::SeqCst)) > 1000;
        strikes = if moved && silent { strikes + 1 } else { 0 };
        if strikes >= 2 {
            strikes = 0;
            if let Some(owner) = crate::platform::window_owner_at(cur.x, cur.y) {
                if owner.outranks_us {
                    // Windows hides input over this app from InSwitch;
                    // reinstalling the hooks would not help.
                    note_blocked_app(&shared, &owner.name);
                    continue;
                }
            }
            if let Some(hook) = HOOK.get() {
                let hwnd = hook.hwnd.load(Ordering::SeqCst);
                if hwnd != 0 {
                    shared.log(
                        "Windows stopped sending mouse input to InSwitch; hooks reinstalled",
                    );
                    unsafe {
                        let _ = PostMessageW(hwnd as _, WM_APP_REHOOK, 0, 0);
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn raw_wndproc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            refresh_screen();
            DISPLAY_CHANGED.store(true, Ordering::SeqCst);
            0
        }
        WM_APP_REHOOK => {
            remove_hooks();
            install_hooks();
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_APP_QUIT => {
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
    }
    let info = &*(lparam as *const KBDLLHOOKSTRUCT);
    let down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
    let up = wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP;
    if !down && !up {
        return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
    }
    let Some(hook) = HOOK.get() else {
        return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
    };
    let vk = info.vkCode;
    let injected = info.flags & LLKHF_INJECTED != 0;

    match vk {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => hook.ctrl.store(down, Ordering::Relaxed),
        VK_MENU | VK_LMENU | VK_RMENU => hook.alt.store(down, Ordering::Relaxed),
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => hook.shift.store(down, Ordering::Relaxed),
        VK_LWIN | VK_RWIN => hook.win.store(down, Ordering::Relaxed),
        _ => {}
    }

    if hook.recording.load(Ordering::Relaxed) && !injected {
        record_key(vk, info.scanCode, info.flags, down);
        return 1;
    }

    if down && !injected {
        if vk == VK_ESCAPE
            && hook.ctrl.load(Ordering::Relaxed)
            && hook.alt.load(Ordering::Relaxed)
            && (is_master_remote() || is_slave_injecting())
        {
            hook.swallow_up.store(vk, Ordering::Relaxed);
            let _ = hook.tx.try_send(HookEvent::Emergency);
            return 1;
        }
        let pressed = current_combo(hook, vk);
        let action = hook
            .triggers
            .read()
            .ok()
            .and_then(|t| t.iter().find(|(c, _)| *c == pressed).map(|(_, i)| *i));
        if let Some(index) = action {
            hook.swallow_up.store(vk, Ordering::Relaxed);
            let _ = hook.tx.try_send(HookEvent::Play(index));
            return 1;
        }
        if hook.role.load(Ordering::Relaxed) == ROLE_MASTER {
            let mirror = hook.hotkey_mirror.load(Ordering::Relaxed);
            if mirror != 0 && pressed == mirror {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                let _ = hook.tx.try_send(HookEvent::ToggleMirror);
                return 1;
            }
            let combo = current_combo(hook, vk);
            let to_master = hook.hotkey_master.load(Ordering::Relaxed);
            let to_slave = hook.hotkey_slave.load(Ordering::Relaxed);
            let lock = hook.hotkey_lock.load(Ordering::Relaxed);
            let taskmgr = hook.hotkey_taskmgr.load(Ordering::Relaxed);
            let edges = hook.hotkey_edges.load(Ordering::Relaxed);
            if lock != 0 && combo == lock {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                let _ = hook.tx.try_send(HookEvent::Lock);
                return 1;
            }
            if is_master_remote() && taskmgr != 0 && combo == taskmgr {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                let _ = hook.tx.try_send(HookEvent::TaskManager);
                return 1;
            }
            if edges != 0 && combo == edges {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                let off = !hook.edges_off.load(Ordering::Relaxed);
                hook.edges_off.store(off, Ordering::Relaxed);
                let _ = hook.tx.try_send(HookEvent::EdgesToggled(off));
                return 1;
            }
            if is_master_remote() && to_master != 0 && combo == to_master {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                let _ = hook.tx.try_send(HookEvent::ReturnHome);
                return 1;
            }
            if !is_master_remote()
                && to_slave != 0
                && combo == to_slave
                && hook.connected.load(Ordering::Relaxed)
                && !hook.in_rdp.load(Ordering::Relaxed)
                && !hook.switching.load(Ordering::Relaxed)
            {
                hook.swallow_up.store(vk, Ordering::Relaxed);
                hook.switching.store(true, Ordering::SeqCst);
                hook.remote.store(true, Ordering::SeqCst);
                let _ = hook.tx.try_send(HookEvent::Enter { pos: None });
                return 1;
            }
        }
    }
    if up && !injected && vk != 0 && hook.swallow_up.load(Ordering::Relaxed) == vk {
        hook.swallow_up.store(0, Ordering::Relaxed);
        return 1;
    }

    if is_master_remote() {
        if injected && !hook.forward_synthetic.load(Ordering::Relaxed) {
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        if up && !injected && is_local_key(hook, vk) {
            // Pressed before control moved to the slave: release it here.
            set_local_key(hook, vk, false);
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        let _ = hook.tx.try_send(HookEvent::Key {
            vk,
            scan: info.scanCode,
            flags: info.flags,
            down,
        });
        return 1;
    }

    if !injected {
        set_local_key(hook, vk, down);
        if hook.mirroring.load(Ordering::Relaxed) && hook.mirror_keys.load(Ordering::Relaxed) {
            let _ = hook.tx.try_send(HookEvent::Key {
                vk,
                scan: info.scanCode,
                flags: info.flags,
                down,
            });
        }
    }
    if is_slave_injecting() && !injected {
        // The master owns this PC's input. Injected keys still pass through.
        return 1;
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

fn button_bit(msg: u32, mouse_data: u32) -> (u32, bool) {
    match msg {
        WM_LBUTTONDOWN => (1, true),
        WM_LBUTTONUP => (1, false),
        WM_RBUTTONDOWN => (2, true),
        WM_RBUTTONUP => (2, false),
        WM_MBUTTONDOWN => (4, true),
        WM_MBUTTONUP => (4, false),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let bit = if (mouse_data >> 16) == 1 { 8 } else { 16 };
            (bit, msg == WM_XBUTTONDOWN)
        }
        _ => (0, false),
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    LAST_MOUSE_HOOK.store(now_ms(), Ordering::Relaxed);
    if code != HC_ACTION as i32 {
        return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
    }
    let info = &*(lparam as *const MSLLHOOKSTRUCT);
    let msg = wparam as u32;
    let hook = match HOOK.get() {
        Some(h) => h,
        None => return CallNextHookEx(ptr::null_mut(), code, wparam, lparam),
    };
    let injected = info.flags & LLMHF_INJECTED != 0;
    let (bit, is_down) = button_bit(msg, info.mouseData);

    if is_master_remote() {
        if injected
            && (msg == WM_MOUSEMOVE || !hook.forward_synthetic.load(Ordering::Relaxed))
        {
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        if bit != 0 && !is_down && hook.local_buttons.load(Ordering::Relaxed) & bit != 0 {
            // Pressed before control moved to the slave: release it here.
            hook.local_buttons.fetch_and(!bit, Ordering::Relaxed);
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        match msg {
            WM_LBUTTONDOWN => send_button(hook, 1, true),
            WM_LBUTTONUP => send_button(hook, 1, false),
            WM_RBUTTONDOWN => send_button(hook, 2, true),
            WM_RBUTTONUP => send_button(hook, 2, false),
            WM_MBUTTONDOWN => send_button(hook, 3, true),
            WM_MBUTTONUP => send_button(hook, 3, false),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let button = if (info.mouseData >> 16) == 1 { 4 } else { 5 };
                send_button(hook, button, msg == WM_XBUTTONDOWN);
            }
            WM_MOUSEWHEEL => {
                let delta = (info.mouseData as i32) >> 16;
                let _ = hook.tx.try_send(HookEvent::Wheel {
                    delta,
                    horizontal: false,
                });
            }
            WM_MOUSEHWHEEL => {
                let delta = (info.mouseData as i32) >> 16;
                let _ = hook.tx.try_send(HookEvent::Wheel {
                    delta,
                    horizontal: true,
                });
            }
            WM_MOUSEMOVE => {
                // Blocking the event here also stops Windows from producing
                // Raw Input for it, so the motion is taken from the hook: the
                // master's cursor stays parked and `pt` is where it would
                // have gone.
                let mut cur = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut cur) != 0 {
                    let dx = info.pt.x - cur.x;
                    let dy = info.pt.y - cur.y;
                    if dx != 0 || dy != 0 {
                        let _ = hook.tx.try_send(HookEvent::RawMove { dx, dy });
                    }
                }
            }
            _ => {}
        }
        return 1;
    }

    if is_slave_injecting() && !injected {
        // The master owns this PC's pointer. Injected motion still passes through.
        return 1;
    }

    if bit != 0 && !injected {
        if is_down {
            hook.local_buttons.fetch_or(bit, Ordering::Relaxed);
        } else {
            hook.local_buttons.fetch_and(!bit, Ordering::Relaxed);
        }
    }

    if !injected && msg == WM_MOUSEMOVE && crate::platform::cursors_hidden() {
        let _ = hook.tx.try_send(HookEvent::ShowCursor);
    }
    if !injected && hook.mirroring.load(Ordering::Relaxed) && hook.mirror_mouse.load(Ordering::Relaxed) {
        mirror_mouse_event(hook, msg, info);
    }

    if msg == WM_MOUSEMOVE
        && hook.role.load(Ordering::Relaxed) == ROLE_MASTER
        && hook.connected.load(Ordering::Relaxed)
        && !hook.switching.load(Ordering::Relaxed)
        && now_ms() >= hook.suppress_until.load(Ordering::Relaxed)
        && transition_check(hook, info.pt)
    {
        return 1;
    }

    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

fn fullscreen_active() -> bool {
    let mut state = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    hr == 0
        && matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
}

/// Decides whether this pointer move switches control to the slave. Returns
/// true when the move must be swallowed (switching, or held at the edge while
/// a delay or double tap is pending).
fn transition_check(hook: &HookState, pt: POINT) -> bool {
    if hook.edges_off.load(Ordering::Relaxed)
        || hook.mirroring.load(Ordering::Relaxed)
        || hook.in_rdp.load(Ordering::Relaxed)
    {
        return false;
    }
    let mut cur = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cur) } == 0 {
        return false;
    }
    let corner = hook.corner.load(Ordering::Relaxed);
    let (target, monitor) = {
        let guard = hook.layout.read().unwrap();
        let Some(layout) = guard.as_ref() else {
            return false;
        };
        let monitor = layout
            .master
            .iter()
            .find(|m| m.contains((cur.x, cur.y)))
            .copied();
        (
            layout.master_exit((cur.x, cur.y), (pt.x, pt.y), corner),
            monitor,
        )
    };
    let Some(target) = target else {
        let near = monitor
            .map(|m| {
                pt.x <= m.left + EDGE_LEAVE_PX
                    || pt.x >= m.right - 1 - EDGE_LEAVE_PX
                    || pt.y <= m.top + EDGE_LEAVE_PX
                    || pt.y >= m.bottom - 1 - EDGE_LEAVE_PX
            })
            .unwrap_or(false);
        if !near {
            hook.at_edge.store(false, Ordering::Relaxed);
        }
        hook.edge_since.store(0, Ordering::Relaxed);
        return false;
    };

    if hook.block_buttons.load(Ordering::Relaxed) && hook.local_buttons.load(Ordering::Relaxed) != 0
    {
        return false;
    }
    let modifier_ok = match hook.modifier.load(Ordering::Relaxed) {
        1 => hook.ctrl.load(Ordering::Relaxed),
        2 => hook.shift.load(Ordering::Relaxed),
        3 => hook.alt.load(Ordering::Relaxed),
        _ => true,
    };
    if !modifier_ok {
        return false;
    }
    if hook.block_fullscreen.load(Ordering::Relaxed) && fullscreen_active() {
        return false;
    }

    let now = now_ms();
    match TransitionMode::from_u8(hook.mode.load(Ordering::Relaxed)) {
        TransitionMode::Immediate => {}
        TransitionMode::Delay => {
            let since = hook.edge_since.load(Ordering::Relaxed);
            if since == 0 {
                hook.edge_since.store(now, Ordering::Relaxed);
                return true;
            }
            if now.saturating_sub(since) < hook.delay_ms.load(Ordering::Relaxed) as u64 {
                return true;
            }
        }
        TransitionMode::DoubleTap => {
            if hook.at_edge.swap(true, Ordering::Relaxed) {
                // Still pressing against the edge after a tap.
                return true;
            }
            let previous = hook.tap_time.swap(now, Ordering::Relaxed);
            if previous == 0 || now.saturating_sub(previous) > DOUBLE_TAP_MS {
                return true;
            }
        }
    }

    hook.edge_since.store(0, Ordering::Relaxed);
    hook.tap_time.store(0, Ordering::Relaxed);
    hook.at_edge.store(false, Ordering::Relaxed);
    if let Some(m) = monitor {
        set_zone((m.left, m.top, m.right, m.bottom));
    }
    hook.switching.store(true, Ordering::SeqCst);
    hook.remote.store(true, Ordering::SeqCst);
    let _ = hook.tx.try_send(HookEvent::Enter { pos: Some(target) });
    true
}

fn send_button(hook: &HookState, button: u8, down: bool) {
    let _ = hook.tx.try_send(HookEvent::Button { button, down });
}

pub fn release_remote(shared: &Shared, leave: Option<(i32, i32)>, warp: bool) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    let was_remote = hook.remote.swap(false, Ordering::SeqCst);
    hook.switching.store(false, Ordering::SeqCst);
    // A pointer still moving when it comes back must not switch straight
    // to the slave again.
    hook.suppress_until.store(now_ms() + 400, Ordering::SeqCst);
    if let Some((x, y)) = leave {
        shared.log(format!("Back on this PC (pointer at {x}, {y})"));
    }
    shared.set_forwarding(false);
    inject_release_all();
    crate::platform::set_cursors_hidden(false);
    if let Some((x, y)) = leave {
        if hook.ripple.load(Ordering::Relaxed) {
            crate::platform::ripple(x, y);
        }
    }
    if warp && (was_remote || leave.is_some()) {
        match leave {
            Some((x, y)) => unsafe {
                let _ = SetCursorPos(x, y);
            },
            None => park_master_cursor(),
        }
    }
    shared.set_message("Local control");
}

pub fn begin_inject(shared: &Shared, pos: Option<(i32, i32)>, resume: bool) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    if hook.role.load(Ordering::SeqCst) != ROLE_SLAVE {
        return;
    }
    refresh_screen();
    hook.slave_mirror.store(false, Ordering::SeqCst);
    crate::platform::set_cursors_hidden(false);
    let last = (
        hook.slave_x.load(Ordering::SeqCst),
        hook.slave_y.load(Ordering::SeqCst),
    );
    let pos = match pos {
        None if resume && crate::monitors::screens().iter().any(|s| s.contains(last)) => Some(last),
        other => other,
    };
    hook.injecting.store(true, Ordering::SeqCst);
    *SPEED_REMAINDER.lock().unwrap() = (0.0, 0.0);
    shared.set_forwarding(true);
    shared.set_message("Controlled by master");
    inject_release_all();

    let screens = crate::monitors::screens();
    let (x, y) = match pos {
        Some(p) => screens
            .iter()
            .find(|s| s.contains(p))
            .or_else(|| screens.first())
            .map(|s| s.clamp(p))
            .unwrap_or(p),
        None => screens
            .iter()
            .find(|s| s.primary)
            .or_else(|| screens.first())
            .map(|s| s.center())
            .unwrap_or((0, 0)),
    };
    unsafe {
        let _ = SetCursorPos(x, y);
    }
    hook.slave_x.store(x, Ordering::SeqCst);
    hook.slave_y.store(y, Ordering::SeqCst);
    hook.slave_last_move.store(now_ms(), Ordering::SeqCst);
    hook.inject_since.store(now_ms(), Ordering::SeqCst);
    if hook.ripple.load(Ordering::Relaxed) {
        crate::platform::ripple(x, y);
    }
    check_blocked_target(shared);
    shared.log(format!("Master took control (pointer at {x}, {y})"));
}

fn send_slave_leave(shared: &Shared, pos: Option<(i32, i32)>) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    hook.injecting.store(false, Ordering::SeqCst);
    shared.set_forwarding(false);
    shared.set_message("Local control");
    let _ = shared.net.send(Msg::Leave { pos });
    inject_release_all();
    if hook.hide_cursor.load(Ordering::Relaxed) {
        crate::platform::set_cursors_hidden(true);
    }
    match pos {
        Some((x, y)) => shared.log(format!(
            "Returned control to master (pointer at {x}, {y} there)"
        )),
        None => shared.log("Returned control to master"),
    }
}

/// The master released control without a pointer transition (emergency
/// release or shortcut). The slave gets its own keyboard and mouse back.
pub fn remote_released(shared: &Shared) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    inject_release_all();
    let mirrored = hook.slave_mirror.swap(false, Ordering::SeqCst);
    if hook.injecting.swap(false, Ordering::SeqCst) {
        shared.set_forwarding(false);
        shared.set_message("Local control");
        shared.log(if mirrored {
            "Mirroring stopped"
        } else {
            "Master released control"
        });
    }
}

pub fn connection_lost(shared: &Shared) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    let was_remote =
        hook.remote.swap(false, Ordering::SeqCst) | hook.injecting.swap(false, Ordering::SeqCst);
    if hook.mirroring.swap(false, Ordering::SeqCst) {
        shared.log("Mirroring stopped: the connection was lost");
    }
    hook.slave_mirror.store(false, Ordering::SeqCst);
    crate::platform::set_cursors_hidden(false);
    hook.switching.store(false, Ordering::SeqCst);
    hook.suppress_until.store(now_ms() + 300, Ordering::SeqCst);
    shared.set_forwarding(false);
    inject_release_all();
    if was_remote && hook.role.load(Ordering::SeqCst) == ROLE_MASTER {
        // Away from the edge, so a reconnect does not switch straight back.
        park_master_cursor();
    }
}

/// Puts the master's cursor in the middle of the transition monitor.
fn park_master_cursor() {
    let (l, t, r, b) = zone_rect();
    unsafe {
        let _ = SetCursorPos((l + r) / 2, (t + b) / 2);
    }
}

pub fn inject_key(vk: u32, scan: u32, flags: u32, down: bool) {
    let extended = flags & LLKHF_EXTENDED != 0;
    let key = KeyPress {
        vk: vk as u16,
        scan: scan as u16,
        extended,
    };
    if down {
        if let Ok(mut keys) = PRESSED_KEYS.lock() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    } else if let Ok(mut keys) = PRESSED_KEYS.lock() {
        keys.retain(|k| *k != key);
    }

    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_KEYBOARD;
    let mut key_input = KEYBDINPUT {
        wVk: 0,
        wScan: scan as u16,
        dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
        time: 0,
        dwExtraInfo: 0x4953_5731,
    };
    if scan == 0 {
        key_input.wVk = vk as u16;
    } else {
        key_input.dwFlags |= KEYEVENTF_SCANCODE;
    }
    if extended {
        key_input.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    }
    input.Anonymous = INPUT_0 { ki: key_input };
    unsafe {
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

pub fn inject_button(button: u8, down: bool) {
    let (flag, bit) = match button {
        1 => (
            if down {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            },
            1u32,
        ),
        2 => (
            if down {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_RIGHTUP
            },
            2u32,
        ),
        3 => (
            if down {
                MOUSEEVENTF_MIDDLEDOWN
            } else {
                MOUSEEVENTF_MIDDLEUP
            },
            4u32,
        ),
        4 | 5 => {
            let data = if button == 4 { 1u32 } else { 2u32 };
            let flags = if down {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            };
            let bit = if button == 4 { 8 } else { 16 };
            send_mouse(0, 0, data, flags);
            update_button_bit(bit, down);
            return;
        }
        _ => return,
    };
    send_mouse(0, 0, 0, flag);
    update_button_bit(bit, down);
}

fn update_button_bit(bit: u32, down: bool) {
    if down {
        PRESSED_BUTTONS.fetch_or(bit, Ordering::SeqCst);
    } else {
        PRESSED_BUTTONS.fetch_and(!bit, Ordering::SeqCst);
    }
}

pub fn inject_wheel(delta: i32, horizontal: bool) {
    let flag = if horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    send_mouse(0, 0, delta as u32, flag);
}

/// Applies the slave pointer speed, keeping fractional motion between events.
fn scale_motion(dx: i32, dy: i32, percent: u32) -> (i32, i32) {
    if percent == 100 {
        return (dx, dy);
    }
    let factor = percent as f32 / 100.0;
    let mut rem = SPEED_REMAINDER.lock().unwrap();
    let fx = dx as f32 * factor + rem.0;
    let fy = dy as f32 * factor + rem.1;
    let (ox, oy) = (fx.trunc(), fy.trunc());
    *rem = (fx - ox, fy - oy);
    (ox as i32, oy as i32)
}

pub fn inject_mouse_move(shared: &Shared, dx: i32, dy: i32) {
    let percent = HOOK
        .get()
        .map(|h| h.speed.load(Ordering::Relaxed))
        .unwrap_or(100);
    let (dx, dy) = scale_motion(dx, dy, percent);
    if dx == 0 && dy == 0 {
        return;
    }
    let Some(hook) = HOOK.get() else {
        send_mouse(dx, dy, 0, MOUSEEVENTF_MOVE);
        return;
    };
    // The motion already carries the master's pointer acceleration, so it is
    // applied as an absolute move: a relative SendInput would be accelerated
    // a second time by this PC. The position is tracked here because
    // GetCursorPos lags behind injected input during fast motion; it is
    // re-read after a pause in case something else moved the cursor.
    let now = now_ms();
    let (mut x, mut y) = (
        hook.slave_x.load(Ordering::Relaxed),
        hook.slave_y.load(Ordering::Relaxed),
    );
    if now.saturating_sub(hook.slave_last_move.swap(now, Ordering::Relaxed)) > 250 {
        let mut cur = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut cur) } != 0 {
            (x, y) = (cur.x, cur.y);
        }
    }
    let (vl, vt, vr, vb) = load_rect(&hook.virt);
    let step = match hook.layout.read().unwrap().as_ref() {
        Some(layout) => layout.slave_step((x, y), (dx, dy)),
        None => SlaveStep::Move((x + dx).clamp(vl, vr - 1), (y + dy).clamp(vt, vb - 1)),
    };
    let (tx, ty) = match step {
        SlaveStep::Move(tx, ty) => (tx.clamp(vl, vr - 1), ty.clamp(vt, vb - 1)),
        SlaveStep::Leave(_, _) if hook.slave_mirror.load(Ordering::Relaxed) => {
            let (l, t, r, b) = mirror_area(hook);
            ((x + dx).clamp(l, r - 1), (y + dy).clamp(t, b - 1))
        }
        SlaveStep::Leave(mx, my) => {
            let settled =
                now.saturating_sub(hook.inject_since.load(Ordering::SeqCst)) >= ENTRY_GRACE_MS;
            if !settled {
                // Just arrived: a pointer still moving back must not bounce
                // straight to the master. Stay at the edge instead.
                let (cx, cy) = (x.clamp(vl, vr - 1), y.clamp(vt, vb - 1));
                (cx, cy)
            } else {
                if hook.injecting.load(Ordering::SeqCst) {
                    send_slave_leave(shared, Some((mx, my)));
                }
                return;
            }
        }
    };
    hook.slave_x.store(tx, Ordering::Relaxed);
    hook.slave_y.store(ty, Ordering::Relaxed);
    let ax = ((tx - vl) as i64 * 65535 / (vr - vl - 1).max(1) as i64) as i32;
    let ay = ((ty - vt) as i64 * 65535 / (vb - vt - 1).max(1) as i64) as i32;
    send_mouse(
        ax,
        ay,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    );
}

pub fn inject_release_all() {
    let keys = PRESSED_KEYS
        .lock()
        .map(|mut keys| std::mem::take(&mut *keys))
        .unwrap_or_default();
    for key in keys {
        let flags = if key.extended { LLKHF_EXTENDED } else { 0 };
        inject_key(key.vk as u32, key.scan as u32, flags, false);
    }
    let buttons = PRESSED_BUTTONS.swap(0, Ordering::SeqCst);
    for (bit, button) in [(1, 1), (2, 2), (4, 3), (8, 4), (16, 5)] {
        if buttons & bit != 0 {
            inject_button(button, false);
        }
    }
}

fn send_mouse(dx: i32, dy: i32, data: u32, flags: u32) {
    let mut input: INPUT = unsafe { zeroed() };
    input.r#type = INPUT_MOUSE;
    input.Anonymous = INPUT_0 {
        mi: MOUSEINPUT {
            dx,
            dy,
            mouseData: data,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: 0x4953_5731,
        },
    };
    unsafe {
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

// ---------------------------------------------------------------------------
// Mirroring
// ---------------------------------------------------------------------------

pub fn is_mirroring() -> bool {
    HOOK.get()
        .map(|h| h.mirroring.load(Ordering::Relaxed))
        .unwrap_or(false)
}

/// This PC's main screen; Windows always puts it at (0, 0).
fn primary_rect() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SM_CXSCREEN, SM_CYSCREEN};
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    (0, 0, w, h)
}

/// Slave: where mirrored pointer motion may go.
fn mirror_area(hook: &HookState) -> (i32, i32, i32, i32) {
    if hook.slave_mirror_primary.load(Ordering::Relaxed) {
        primary_rect()
    } else {
        load_rect(&hook.virt)
    }
}

fn normalize(pt: (i32, i32), (l, t, r, b): (i32, i32, i32, i32)) -> (u16, u16) {
    let fx = (pt.0 - l).clamp(0, (r - l - 1).max(0)) as i64 * 65535 / (r - l - 1).max(1) as i64;
    let fy = (pt.1 - t).clamp(0, (b - t - 1).max(0)) as i64 * 65535 / (b - t - 1).max(1) as i64;
    (fx as u16, fy as u16)
}

/// Master: the area mirrored pointer positions are measured against.
fn mirror_source(hook: &HookState) -> (i32, i32, i32, i32) {
    if hook.mirror_on_primary.load(Ordering::Relaxed) {
        primary_rect()
    } else {
        load_rect(&hook.virt)
    }
}

/// Master: starts or stops copying this PC's input to the slave. False when
/// it could not start.
pub fn set_mirroring(shared: &Shared, on: bool) -> bool {
    let Some(hook) = HOOK.get() else {
        return false;
    };
    if !on {
        if hook.mirroring.swap(false, Ordering::SeqCst) {
            let _ = shared.net.send(Msg::ReleaseAll);
            let _ = shared.net.send(Msg::Mirror {
                on: false,
                primary_only: false,
            });
            shared.log("Stopped mirroring");
            shared.set_message("Local control");
        }
        return true;
    }
    if hook.role.load(Ordering::SeqCst) != ROLE_MASTER || !hook.connected.load(Ordering::SeqCst) {
        shared.log("Cannot mirror: the slave is not connected");
        return false;
    }
    if is_master_remote() {
        let _ = shared.net.send(Msg::ReleaseAll);
        release_remote(shared, None, true);
    }
    let (primary_only, sync) = {
        let cfg = shared.config.read().unwrap();
        (
            cfg.mirror_primary_only,
            cfg.mirror_absolute || cfg.mirror_sync_cursor,
        )
    };
    refresh_screen();
    if !shared.net.send(Msg::Mirror {
        on: true,
        primary_only,
    }) {
        return false;
    }
    let mut cur = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut cur);
    }
    hook.mirror_last[0].store(cur.x, Ordering::SeqCst);
    hook.mirror_last[1].store(cur.y, Ordering::SeqCst);
    hook.mirroring.store(true, Ordering::SeqCst);
    if sync && hook.mirror_mouse.load(Ordering::SeqCst) {
        let (x, y) = normalize((cur.x, cur.y), mirror_source(hook));
        let _ = shared.net.send(Msg::MirrorMove { x, y });
    }
    shared.log("Mirroring input to the slave");
    shared.set_message("Mirroring input to the slave");
    true
}

fn mirror_mouse_event(hook: &HookState, msg: u32, info: &MSLLHOOKSTRUCT) {
    match msg {
        WM_LBUTTONDOWN => send_button(hook, 1, true),
        WM_LBUTTONUP => send_button(hook, 1, false),
        WM_RBUTTONDOWN => send_button(hook, 2, true),
        WM_RBUTTONUP => send_button(hook, 2, false),
        WM_MBUTTONDOWN => send_button(hook, 3, true),
        WM_MBUTTONUP => send_button(hook, 3, false),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let button = if (info.mouseData >> 16) == 1 { 4 } else { 5 };
            send_button(hook, button, msg == WM_XBUTTONDOWN);
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let _ = hook.tx.try_send(HookEvent::Wheel {
                delta: (info.mouseData as i32) >> 16,
                horizontal: msg == WM_MOUSEHWHEEL,
            });
        }
        WM_MOUSEMOVE => {
            let (x, y) = (info.pt.x, info.pt.y);
            let lx = hook.mirror_last[0].swap(x, Ordering::Relaxed);
            let ly = hook.mirror_last[1].swap(y, Ordering::Relaxed);
            let source = mirror_source(hook);
            if hook.mirror_on_primary.load(Ordering::Relaxed)
                && !(x >= source.0 && x < source.2 && y >= source.1 && y < source.3)
            {
                return;
            }
            if hook.mirror_abs.load(Ordering::Relaxed) {
                let (nx, ny) = normalize((x, y), source);
                let _ = hook.tx.try_send(HookEvent::MirrorAbs { x: nx, y: ny });
            } else if x != lx || y != ly {
                let _ = hook.tx.try_send(HookEvent::RawMove {
                    dx: x - lx,
                    dy: y - ly,
                });
            }
        }
        _ => {}
    }
}

/// Slave: the master started or stopped mirroring.
pub fn slave_mirror(shared: &Shared, on: bool, primary_only: bool) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    if hook.role.load(Ordering::SeqCst) != ROLE_SLAVE {
        return;
    }
    inject_release_all();
    refresh_screen();
    if on {
        hook.slave_mirror_primary.store(primary_only, Ordering::SeqCst);
        hook.slave_mirror.store(true, Ordering::SeqCst);
        hook.injecting.store(true, Ordering::SeqCst);
        *SPEED_REMAINDER.lock().unwrap() = (0.0, 0.0);
        let mut cur = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut cur);
        }
        hook.slave_x.store(cur.x, Ordering::SeqCst);
        hook.slave_y.store(cur.y, Ordering::SeqCst);
        hook.slave_last_move.store(now_ms(), Ordering::SeqCst);
        hook.inject_since.store(now_ms(), Ordering::SeqCst);
        shared.log("The master is mirroring its input to this PC");
        shared.set_message("Mirroring the master's input");
    } else if hook.slave_mirror.swap(false, Ordering::SeqCst) {
        hook.injecting.store(false, Ordering::SeqCst);
        shared.log("Mirroring stopped");
        shared.set_message("Local control");
    }
}

/// Slave: a mirrored absolute pointer position.
pub fn mirror_move(x: u16, y: u16) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    if !hook.slave_mirror.load(Ordering::Relaxed) {
        return;
    }
    let (l, t, r, b) = mirror_area(hook);
    let tx = l + (x as i64 * (r - l - 1).max(0) as i64 / 65535) as i32;
    let ty = t + (y as i64 * (b - t - 1).max(0) as i64 / 65535) as i32;
    hook.slave_x.store(tx, Ordering::Relaxed);
    hook.slave_y.store(ty, Ordering::Relaxed);
    hook.slave_last_move.store(now_ms(), Ordering::Relaxed);
    let (vl, vt, vr, vb) = load_rect(&hook.virt);
    let ax = ((tx - vl) as i64 * 65535 / (vr - vl - 1).max(1) as i64) as i32;
    let ay = ((ty - vt) as i64 * 65535 / (vb - vt - 1).max(1) as i64) as i32;
    send_mouse(
        ax,
        ay,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    );
}

// ---------------------------------------------------------------------------
// Macros and key bindings
// ---------------------------------------------------------------------------

static RECORDED: Mutex<Vec<MacroKey>> = Mutex::new(Vec::new());
const MAX_RECORDED: usize = 2000;

/// Starts recording keystrokes for a macro. Keys typed while recording are
/// kept from other apps.
pub fn start_recording() {
    RECORDED.lock().unwrap().clear();
    if let Some(hook) = HOOK.get() {
        hook.recording.store(true, Ordering::SeqCst);
    }
}

/// Stops recording and returns the keystrokes.
pub fn stop_recording() -> Vec<MacroKey> {
    if let Some(hook) = HOOK.get() {
        hook.recording.store(false, Ordering::SeqCst);
    }
    std::mem::take(&mut *RECORDED.lock().unwrap())
}

pub fn recorded_keys() -> Vec<MacroKey> {
    RECORDED.lock().unwrap().clone()
}

fn record_key(vk: u32, scan: u32, flags: u32, down: bool) {
    if let Ok(mut keys) = RECORDED.try_lock() {
        if keys.len() < MAX_RECORDED {
            // Auto-repeat of a held key is not recorded.
            let repeat = down
                && keys
                    .iter()
                    .rev()
                    .find(|k| k.vk == vk as u16)
                    .map(|k| k.down)
                    .unwrap_or(false);
            if !repeat {
                keys.push(MacroKey {
                    vk: vk as u16,
                    scan: scan as u16,
                    extended: flags & LLKHF_EXTENDED != 0,
                    down,
                });
            }
        }
    }
}

fn play_action(shared: &Shared, index: usize) {
    let Some(hook) = HOOK.get() else {
        return;
    };
    let Some((target, keys)) = hook.actions.read().unwrap().get(index).cloned() else {
        return;
    };
    let remote = match target {
        KeyTarget::Active => is_master_remote(),
        KeyTarget::This => false,
        KeyTarget::Other => true,
    };
    if remote {
        if !shared.net.send(Msg::PlayKeys(keys)) {
            shared.log("Macro not sent: the other PC is not connected");
        }
        return;
    }
    // The shortcut's own modifier keys are still held; wait for them so they
    // do not combine with the played keys.
    let deadline = now_ms() + 1500;
    while now_ms() < deadline
        && (hook.ctrl.load(Ordering::Relaxed)
            || hook.alt.load(Ordering::Relaxed)
            || hook.shift.load(Ordering::Relaxed)
            || hook.win.load(Ordering::Relaxed))
    {
        thread::sleep(Duration::from_millis(10));
    }
    play_keys(&keys);
}

/// Keys from the other PC's macro or binding.
pub fn play_from_peer(shared: &Shared, keys: Vec<MacroKey>) {
    if is_injecting() {
        // Modifiers of the master's shortcut were forwarded before it was
        // recognised; release them so they do not combine.
        inject_release_all();
    }
    let _ = shared;
    thread::spawn(move || play_keys(&keys));
}

fn play_keys(keys: &[MacroKey]) {
    let mut held: Vec<MacroKey> = Vec::new();
    for key in keys {
        let flags = if key.extended { LLKHF_EXTENDED } else { 0 };
        inject_key(key.vk as u32, key.scan as u32, flags, key.down);
        if key.down {
            held.push(*key);
        } else {
            held.retain(|k| k.vk != key.vk);
        }
        thread::sleep(Duration::from_millis(3));
    }
    // A recording that stopped while a key was held must not leave it down.
    for key in held {
        let flags = if key.extended { LLKHF_EXTENDED } else { 0 };
        inject_key(key.vk as u32, key.scan as u32, flags, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_scaling_keeps_fractions() {
        *SPEED_REMAINDER.lock().unwrap() = (0.0, 0.0);
        let mut total = 0;
        for _ in 0..4 {
            total += scale_motion(1, 0, 50).0;
        }
        assert_eq!(total, 2);
        assert_eq!(scale_motion(3, -3, 100), (3, -3));
    }
}
