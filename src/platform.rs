use anyhow::Result;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Shutdown::LockWorkStation;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

pub fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn set_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Keeps Windows 11 from throttling InSwitch when its window is minimised
/// or hidden. Throttled, the input hooks answer too slowly and Windows
/// removes them, which stops control of the other PC.
pub fn disable_background_throttling() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
        ABOVE_NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        PROCESS_POWER_THROTTLING_STATE,
    };
    unsafe {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let process = GetCurrentProcess();
        let _ = SetProcessInformation(
            process,
            ProcessPowerThrottling,
            &state as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        let _ = SetPriorityClass(process, ABOVE_NORMAL_PRIORITY_CLASS);
    }
}

/// Raises the calling thread's priority: time critical for the input hook
/// thread, highest for the threads that forward or inject input.
pub fn boost_current_thread(time_critical: bool) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
    };
    unsafe {
        let _ = SetThreadPriority(
            GetCurrentThread(),
            if time_critical {
                THREAD_PRIORITY_TIME_CRITICAL
            } else {
                THREAD_PRIORITY_HIGHEST
            },
        );
    }
}

pub fn lock_workstation() {
    unsafe {
        let _ = LockWorkStation();
    }
}

pub struct InstanceGuard {
    handle: HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub fn single_instance() -> Option<InstanceGuard> {
    let name = wide("Local\\InSwitch.SingleInstance");
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if handle.is_null() {
            return Some(InstanceGuard { handle });
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(InstanceGuard { handle })
    }
}

pub fn message_box(title: &str, text: &str, icon: u32) {
    let title = wide(title);
    let text = wide(text);
    unsafe {
        let _ = MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | icon,
        );
    }
}

pub fn already_running_notice() {
    message_box(
        "InSwitch",
        "InSwitch is already running.\n\nUse the tray icon to open its settings.",
        MB_ICONINFORMATION,
    );
}

pub fn error_box(text: &str) {
    message_box(
        "InSwitch",
        text,
        windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
    );
}

pub fn info_box(text: &str) {
    message_box("InSwitch", text, MB_ICONINFORMATION);
}

/// True when Windows apps are set to dark mode.
pub fn system_uses_dark() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|light| light == 0)
        .unwrap_or(false)
}

/// The user's Windows accent colour as RGB.
pub fn accent_color() -> Option<[u8; 3]> {
    let value: u32 = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\DWM")
        .and_then(|key| key.get_value("AccentColor"))
        .ok()?;
    // Stored as 0xAABBGGRR.
    Some([
        (value & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        ((value >> 16) & 0xFF) as u8,
    ])
}

/// Gives the settings window a Windows 11 title bar that matches the theme:
/// dark or light caption buttons, a caption colour equal to the page
/// background and rounded corners. Returns false until the window exists.
pub fn style_main_window(dark: bool, caption: [u8; 3]) -> bool {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GetWindowLongW, GetWindowTextW, GWL_STYLE, WS_CAPTION,
    };

    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if style & WS_CAPTION != WS_CAPTION {
            return 1;
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "InSwitch" {
            *(data as *mut HWND) = hwnd;
            return 0;
        }
        1
    }

    unsafe {
        let mut hwnd: HWND = std::ptr::null_mut();
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(find),
            &mut hwnd as *mut HWND as LPARAM,
        );
        if hwnd.is_null() {
            return false;
        }
        let dark_flag: BOOL = dark as BOOL;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_flag as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
        let colorref: u32 =
            caption[0] as u32 | (caption[1] as u32) << 8 | (caption[2] as u32) << 16;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            &colorref as *const u32 as *const _,
            4,
        );
        let round: u32 = 2; // DWMWCP_ROUND
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &round as *const u32 as *const _,
            4,
        );
        true
    }
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
    if enabled {
        let exe = std::env::current_exe()?;
        let value = format!("\"{}\" --tray", exe.display());
        key.set_value("InSwitch", &value)?;
    } else {
        match key.delete_value("InSwitch") {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Administrator rights
// ---------------------------------------------------------------------------

fn token_elevated(process: HANDLE) -> Option<bool> {
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        (ok != 0).then_some(elevation.TokenIsElevated != 0)
    }
}

/// True when InSwitch runs with administrator rights.
pub fn is_elevated() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    token_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

/// The app that owns the window at a screen point: its process id and file
/// name, and whether it runs with more rights than InSwitch. Windows
/// hides input going to such an app from InSwitch and blocks input
/// InSwitch sends to it.
pub struct WindowOwner {
    pub name: String,
    pub outranks_us: bool,
}

pub fn window_owner_at(x: i32, y: i32) -> Option<WindowOwner> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetWindowThreadProcessId, WindowFromPoint, GA_ROOT,
    };
    unsafe {
        let hwnd = WindowFromPoint(POINT { x, y });
        if hwnd.is_null() {
            return None;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let mut pid = 0u32;
        GetWindowThreadProcessId(if root.is_null() { hwnd } else { root }, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Some(WindowOwner {
                name: format!("process {pid}"),
                outranks_us: !is_elevated(),
            });
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let name =
            if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
                != 0
            {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                path.rsplit('\\').next().unwrap_or(&path).to_string()
            } else {
                format!("process {pid}")
            };
        // A token we may not even read belongs to a more privileged app.
        let elevated = token_elevated(process);
        CloseHandle(process);
        let outranks_us = !is_elevated() && elevated != Some(false);
        Some(WindowOwner { name, outranks_us })
    }
}

/// Starts InSwitch again with administrator rights (Windows asks for
/// consent). Returns false when that was refused or failed.
/// Runs a program with administrator rights (Windows asks first). False
/// when it could not start or the prompt was refused.
pub fn run_elevated(program: &std::path::Path, params: &str) -> bool {
    shell_execute("runas", &program.to_string_lossy(), params)
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    shell_execute("open", url, "");
}

fn shell_execute(verb: &str, file: &str, params: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (verb, file, params) = (wide(verb), wide(file), wide(params));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

pub fn relaunch_as_admin() -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--after-restart")
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a
            }
        })
        .collect();
    args.push("--after-restart".into());
    let exe = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(&args.join(" "));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

// ---------------------------------------------------------------------------
// Power
// ---------------------------------------------------------------------------

/// While connected, keeps Windows from going to sleep. Applies to the
/// calling thread, which must stay alive (the network supervisor).
pub fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };
    unsafe {
        SetThreadExecutionState(if on {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        });
    }
}

/// Shuts the PC down after a short warning (cancel with `shutdown /a`).
pub fn shutdown_pc(reason: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("shutdown")
        .args(["/s", "/t", "20", "/c", reason])
        .creation_flags(0x0800_0000)
        .spawn()?;
    Ok(())
}

pub fn sleep_pc() {
    use windows_sys::Win32::System::Power::SetSuspendState;
    unsafe {
        let _ = SetSuspendState(0, 0, 0);
    }
}

// ---------------------------------------------------------------------------
// Autostart
// ---------------------------------------------------------------------------

const TASK_NAME: &str = "InSwitch";

fn run_hidden(program: &str, args: &[&str]) -> Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    Ok(std::process::Command::new(program)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()?)
}

/// Starts InSwitch at sign-in. With `elevated`, a scheduled task starts it
/// with administrator rights and no consent prompt; creating that task needs
/// administrator rights itself.
pub fn set_autostart_mode(enabled: bool, elevated: bool) -> Result<()> {
    if enabled && elevated {
        if !is_elevated() {
            anyhow::bail!(
                "starting with administrator rights at sign-in can only be set up while InSwitch runs as administrator"
            );
        }
        let exe = std::env::current_exe()?;
        let command = format!("\"{}\" --tray", exe.display());
        let out = run_hidden(
            "schtasks",
            &[
                "/Create", "/F", "/TN", TASK_NAME, "/TR", &command, "/SC", "ONLOGON", "/RL",
                "HIGHEST",
            ],
        )?;
        if !out.status.success() {
            anyhow::bail!(
                "could not create the sign-in task: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        set_autostart(false)?;
    } else {
        if task_exists() {
            let _ = run_hidden("schtasks", &["/Delete", "/F", "/TN", TASK_NAME]);
        }
        set_autostart(enabled)?;
    }
    Ok(())
}

/// The app used to be called InputSwitch. Copies its settings to the new
/// folder (once) and removes its autostart entries. True when settings were
/// copied.
pub fn migrate_old_name(new_config: &std::path::Path) -> bool {
    let mut copied = false;
    if !new_config.exists() {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let old = std::path::PathBuf::from(appdata)
                .join("InputSwitch")
                .join("config.toml");
            if old.exists() {
                if let Some(parent) = new_config.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                copied = std::fs::copy(&old, new_config).is_ok();
            }
        }
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        winreg::enums::KEY_ALL_ACCESS,
    ) {
        let _ = key.delete_value("InputSwitch");
    }
    if run_hidden("schtasks", &["/Query", "/TN", "InputSwitch"])
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        let _ = run_hidden("schtasks", &["/Delete", "/F", "/TN", "InputSwitch"]);
    }
    copied
}

/// Points the autostart entry at this exe, for example after the app was
/// installed or moved.
pub fn refresh_autostart(run_as_admin: bool) {
    if task_exists() {
        if is_elevated() {
            let _ = set_autostart_mode(true, true);
        }
    } else if !(run_as_admin && is_elevated()) {
        let _ = set_autostart(true);
    } else {
        let _ = set_autostart_mode(true, true);
    }
}

fn task_exists() -> bool {
    run_hidden("schtasks", &["/Query", "/TN", TASK_NAME])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Opens Task Manager. Started through the shell so Windows can ask for
/// administrator rights when it needs them.
pub fn open_task_manager() {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd")
        .args(["/c", "start", "", "taskmgr.exe"])
        .creation_flags(0x0800_0000)
        .spawn();
}

use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

static CURSORS_HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn cursors_hidden() -> bool {
    CURSORS_HIDDEN.load(Ordering::SeqCst)
}

/// Hides or shows the mouse pointer everywhere by swapping the system
/// cursors for blank ones; showing reloads the user's cursor scheme.
pub fn set_cursors_hidden(hide: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateCursor, SetSystemCursor, SYSTEM_CURSOR_ID};
    if CURSORS_HIDDEN.swap(hide, Ordering::SeqCst) == hide {
        return;
    }
    unsafe {
        if hide {
            let and_mask = [0xFFu8; 128];
            let xor_mask = [0u8; 128];
            let hinstance = GetModuleHandleW(std::ptr::null());
            for id in [
                32512u32, 32513, 32514, 32515, 32516, 32642, 32643, 32644, 32645, 32646, 32648,
                32649, 32650, 32651,
            ] {
                let cursor = CreateCursor(hinstance, 0, 0, 32, 32, and_mask.as_ptr().cast(), xor_mask.as_ptr().cast());
                if !cursor.is_null() {
                    SetSystemCursor(cursor, id as SYSTEM_CURSOR_ID);
                }
            }
        } else {
            restore_cursors();
        }
    }
}

/// Reloads the user's cursor scheme (also undoes a hide left behind by a
/// crash).
pub fn restore_cursors() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_SETCURSORS};
    unsafe {
        SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), 0);
    }
}

/// Briefly shows expanding rings around (x, y) so the arriving pointer is
/// easy to find.
pub fn ripple(x: i32, y: i32) {
    std::thread::spawn(move || unsafe { ripple_window(x, y) });
}

unsafe fn ripple_window(x: i32, y: i32) {
    use windows_sys::Win32::Graphics::Gdi::{
        CreatePen, CreateSolidBrush, DeleteObject, Ellipse, FillRect, GetDC, GetStockObject,
        ReleaseDC, SelectObject, NULL_BRUSH, PS_SOLID,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, SetLayeredWindowAttributes, ShowWindow, LWA_COLORKEY, MSG, PM_REMOVE,
        SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    const SIZE: i32 = 140;
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    let hinstance = GetModuleHandleW(std::ptr::null());
    let class = wide("InSwitchRipple");
    if !REGISTERED.swap(true, Ordering::SeqCst) {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(DefWindowProcW);
        wc.hInstance = hinstance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
    }
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.as_ptr(),
        std::ptr::null(),
        WS_POPUP,
        x - SIZE / 2,
        y - SIZE / 2,
        SIZE,
        SIZE,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return;
    }
    SetLayeredWindowAttributes(hwnd, 0, 0, LWA_COLORKEY);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let dc = GetDC(hwnd);
    let black = CreateSolidBrush(0);
    let all = windows_sys::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right: SIZE,
        bottom: SIZE,
    };
    let c = SIZE / 2;
    for frame in 0..22 {
        FillRect(dc, &all, black);
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        for (offset, width) in [(0, 4), (18, 3), (36, 2)] {
            let r = 4 + frame * 3 - offset;
            if r > 2 && r < c - 2 {
                // Cyan, as COLORREF 0x00BBGGRR.
                let pen = CreatePen(PS_SOLID, width, 0x00FF_D400);
                let old_pen = SelectObject(dc, pen);
                Ellipse(dc, c - r, c - r, c + r, c + r);
                SelectObject(dc, old_pen);
                DeleteObject(pen);
            }
        }
        SelectObject(dc, old_brush);
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
        std::thread::sleep(std::time::Duration::from_millis(18));
    }
    DeleteObject(black);
    ReleaseDC(hwnd, dc);
    DestroyWindow(hwnd);
}
