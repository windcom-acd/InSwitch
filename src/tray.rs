use crate::platform::wide;
use crate::state::{AppCmd, Shared};
use std::mem::zeroed;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, TrackPopupMenu,
    TranslateMessage, HICON, IDI_APPLICATION, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_POPUP,
};

const TRAY_CALLBACK: u32 = WM_APP + 1;
const MENU_SETTINGS: usize = 1;
const MENU_TOGGLE: usize = 2;
const MENU_LOCK: usize = 3;
const MENU_EXIT: usize = 4;
const MENU_MIRROR: usize = 5;

static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);
static TRAY_ICON: AtomicUsize = AtomicUsize::new(0);
/// Icons for: waiting/paused, connected, controlling, error.
static TRAY_ICONS: OnceLock<[usize; 4]> = OnceLock::new();

/// Builds an HICON from the app icon tinted with `tile`.
fn create_icon(tile: [u8; 3]) -> HICON {
    const SIZE: u32 = 32;
    let rgba = crate::icon::render(SIZE, tile);
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let and_mask = vec![0u8; (SIZE * SIZE / 8) as usize];
    unsafe {
        CreateIcon(
            GetModuleHandleW(ptr::null()),
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            and_mask.as_ptr(),
            bgra.as_ptr(),
        )
    }
}

fn state_icon() -> HICON {
    let Some(icons) = TRAY_ICONS.get() else {
        return TRAY_ICON.load(Ordering::SeqCst) as HICON;
    };
    let Some(shared) = TRAY_SHARED.get() else {
        return icons[0] as HICON;
    };
    let (connected, forwarding, _, message) = shared.snapshot_status();
    let index = if forwarding {
        2
    } else if connected {
        1
    } else if message.starts_with("Pairing failed") || message.starts_with("Network error") {
        3
    } else {
        0
    };
    icons[index] as HICON
}
static TRAY_SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

pub fn start(shared: Arc<Shared>) {
    let _ = TRAY_SHARED.set(shared);
    thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = wide("InSwitchTray");
        let title = wide("InSwitch");
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(tray_wndproc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class_name.as_ptr();
        if RegisterClassW(&wc) == 0 {
            if let Some(shared) = TRAY_SHARED.get() {
                shared.log("Failed to register tray window class");
            }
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
            if let Some(shared) = TRAY_SHARED.get() {
                shared.log("Failed to create tray window");
            }
            return;
        }
        TRAY_HWND.store(hwnd as usize, Ordering::SeqCst);
        let fallback = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
        let make = |tile: [u8; 3]| {
            let icon = create_icon(tile);
            if icon.is_null() {
                fallback as usize
            } else {
                icon as usize
            }
        };
        let _ = TRAY_ICONS.set([
            make(crate::icon::GREY),
            make(crate::icon::BLUE),
            make(crate::icon::GREEN),
            make(crate::icon::AMBER),
        ]);
        let icon = state_icon();
        TRAY_ICON.store(icon as usize, Ordering::SeqCst);

        let nid = make_nid(hwnd, icon, "InSwitch starting…");
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            if let Some(shared) = TRAY_SHARED.get() {
                shared.log("Failed to add tray icon");
            }
        }
        SetTimer(hwnd, 1, 1000, None);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

pub fn stop() {
    let hwnd = TRAY_HWND.load(Ordering::SeqCst);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
        }
    }
}

fn make_nid(
    hwnd: HWND,
    icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    tip: &str,
) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK;
    nid.hIcon = icon;
    let tip: Vec<u16> = wide(tip);
    let count = tip.len().min(nid.szTip.len());
    nid.szTip[..count].copy_from_slice(&tip[..count]);
    nid
}

fn tray_tip() -> String {
    let Some(shared) = TRAY_SHARED.get() else {
        return "InSwitch".into();
    };
    let (connected, forwarding, _peer, message) = shared.snapshot_status();
    let enabled = shared.enabled.load(Ordering::SeqCst);
    let role = shared.config.read().unwrap().role;
    let state = if forwarding {
        "controlling slave"
    } else if !enabled {
        "paused"
    } else if connected {
        "connected"
    } else {
        "waiting"
    };
    format!("InSwitch — {role} — {state}\n{message}")
}

unsafe extern "system" fn tray_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        TRAY_CALLBACK => {
            let event = (lparam as u32) & 0xFFFF;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    crate::ui::show();
                }
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wparam == 1 {
                let icon = state_icon();
                TRAY_ICON.store(icon as usize, Ordering::SeqCst);
                let nid = make_nid(hwnd, icon, &tray_tip());
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
            0
        }
        WM_CLOSE => {
            let icon = TRAY_ICON.load(Ordering::SeqCst) as _;
            let nid = make_nid(hwnd, icon, "");
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let Some(shared) = TRAY_SHARED.get() else {
        return;
    };
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let (connected, forwarding, _peer, message) = shared.snapshot_status();
    let enabled = shared.enabled.load(Ordering::SeqCst);

    let status = format!(
        "{} — {}",
        if forwarding {
            "Controlling"
        } else if connected {
            "Connected"
        } else if enabled {
            "Waiting"
        } else {
            "Paused"
        },
        message
    );
    let status = wide(&status);
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, status.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

    let settings = wide("Open settings");
    AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
    let toggle = wide(if enabled { "Disconnect" } else { "Connect" });
    AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle.as_ptr());
    let lock = wide("Lock all PCs");
    AppendMenuW(menu, MF_STRING, MENU_LOCK, lock.as_ptr());
    let is_master = shared.config.read().map(|c| c.role == crate::config::Role::Master).unwrap_or(false);
    let mirroring = crate::input::is_mirroring();
    if is_master && (connected || mirroring) {
        let mirror = wide(if mirroring { "Stop mirroring" } else { "Mirror input to the slave" });
        AppendMenuW(menu, MF_STRING, MENU_MIRROR, mirror.as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    let exit = wide("Exit InSwitch");
    AppendMenuW(menu, MF_STRING, MENU_EXIT, exit.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    ) as usize;
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, 0, 0, 0);

    match command {
        MENU_SETTINGS => crate::ui::show(),
        MENU_TOGGLE => {
            shared.enabled.store(!enabled, Ordering::SeqCst);
            let _ = shared.cmd_tx.send(AppCmd::Reconnect);
        }
        MENU_LOCK => {
            let _ = shared.cmd_tx.send(AppCmd::LockAll);
        }
        MENU_MIRROR => {
            crate::input::set_mirroring(shared, !crate::input::is_mirroring());
        }
        MENU_EXIT => {
            shared.log("Exit requested from the tray");
            shared.request_exit();
            crate::ui::request_exit();
            // Removes the tray icon now; the process may end before this
            // thread gets another message.
            let icon = TRAY_ICON.load(Ordering::SeqCst) as _;
            let nid = make_nid(hwnd, icon, "");
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
            crate::force_exit_after(std::time::Duration::from_millis(1500));
        }
        _ => {}
    }
}
