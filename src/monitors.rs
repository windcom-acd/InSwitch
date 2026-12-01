//! Display enumeration for the monitor layout and per-monitor edge transitions.

use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// GDI device name, for example `\\.\DISPLAY1`. Stored in the config.
    pub device: String,
    /// Short number shown in the UI, taken from the device name.
    pub number: u32,
    pub primary: bool,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

unsafe extern "system" fn enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list = &mut *(data as *mut Vec<Monitor>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(
        hmonitor,
        &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
    ) != 0
    {
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device = String::from_utf16_lossy(&info.szDevice[..len]);
        let number = device
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .unwrap_or(list.len() as u32 + 1);
        let r = info.monitorInfo.rcMonitor;
        list.push(Monitor {
            device,
            number,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        });
    }
    1
}

/// All attached monitors in physical (per-monitor DPI aware) coordinates,
/// sorted left to right, then top to bottom.
pub fn list() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_proc),
            &mut list as *mut Vec<Monitor> as LPARAM,
        );
    }
    list.sort_by_key(|m| (m.left, m.top));
    list
}

/// Rectangle of the monitor with this device name, if it is attached.
pub fn find(device: &str) -> Option<(i32, i32, i32, i32)> {
    if device.is_empty() {
        return None;
    }
    list()
        .into_iter()
        .find(|m| m.device.eq_ignore_ascii_case(device))
        .map(|m| (m.left, m.top, m.right, m.bottom))
}

/// All monitors as plain rectangles, for the shared layout.
pub fn screens() -> Vec<crate::config::ScreenRect> {
    list()
        .into_iter()
        .map(|m| crate::config::ScreenRect {
            left: m.left,
            top: m.top,
            right: m.right,
            bottom: m.bottom,
            primary: m.primary,
        })
        .collect()
}
