//! Window enumeration and environment facts.

use super::{DpiScope, handle_of, hwnd, win_err};
use crate::error::Result;
use crate::types::{Rect, WindowHandle};
use crate::window::WindowInfo;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClassNameW, GetClientRect, GetForegroundWindow, GetSystemMetrics,
    GetWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, WM_CLOSE,
};
use windows::core::BOOL;

unsafe extern "system" fn collect_window(window: HWND, param: LPARAM) -> BOOL {
    // SAFETY: `param` is the address of the `Vec<HWND>` owned by
    // `enum_windows`, which stays alive and is not otherwise accessed for the
    // whole (synchronous) EnumWindows call.
    let list = unsafe { &mut *(param.0 as *mut Vec<HWND>) };
    list.push(window);
    BOOL::from(true)
}

pub(super) fn to_rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn describe(window: HWND, foreground: HWND) -> Result<Option<WindowInfo>> {
    // SAFETY (whole function): every call takes a window handle by value and
    // writes only into local buffers that are valid for the call. A handle
    // that became invalid in between makes the calls fail, which is handled.
    if !unsafe { IsWindow(Some(window)) }.as_bool() {
        return Ok(None);
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    let mut text = [0u16; 512];
    let title_len = unsafe { GetWindowTextW(window, &mut text) }.max(0) as usize;
    let title = String::from_utf16_lossy(&text[..title_len]);
    let class_len = unsafe { GetClassNameW(window, &mut text) }.max(0) as usize;
    let class_name = String::from_utf16_lossy(&text[..class_len]);

    let mut bounds = RECT::default();
    if unsafe { GetWindowRect(window, &mut bounds) }.is_err() {
        // Destroyed between IsWindow and here.
        return Ok(None);
    }
    let mut client = RECT::default();
    let mut origin = POINT::default();
    let client_bounds = if unsafe { GetClientRect(window, &mut client) }.is_ok()
        && unsafe { ClientToScreen(window, &mut origin) }.as_bool()
    {
        Rect::new(
            origin.x,
            origin.y,
            origin.x + client.right,
            origin.y + client.bottom,
        )
    } else {
        Rect::default()
    };
    Ok(Some(WindowInfo {
        handle: handle_of(window),
        pid,
        title,
        class_name,
        bounds: to_rect(bounds),
        client_bounds,
        visible: unsafe { IsWindowVisible(window) }.as_bool(),
        minimized: unsafe { IsIconic(window) }.as_bool(),
        foreground: window == foreground,
        owned: unsafe { GetWindow(window, GW_OWNER) }.is_ok_and(|owner| !owner.0.is_null()),
        dpi: unsafe { GetDpiForWindow(window) },
    }))
}

pub(crate) fn enum_windows() -> Result<Vec<WindowInfo>> {
    let _dpi = DpiScope::enter();
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: the callback only dereferences the pointer to `handles`, which
    // outlives this synchronous call.
    unsafe { EnumWindows(Some(collect_window), LPARAM(&raw mut handles as isize)) }
        .map_err(|e| win_err("EnumWindows", e))?;
    // SAFETY: no arguments; returns a handle value or null.
    let foreground = unsafe { GetForegroundWindow() };
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Some(info) = describe(h, foreground)? {
            out.push(info);
        }
    }
    Ok(out)
}

pub(crate) fn window_info(window: WindowHandle) -> Result<Option<WindowInfo>> {
    let _dpi = DpiScope::enter();
    // SAFETY: no arguments; returns a handle value or null.
    let foreground = unsafe { GetForegroundWindow() };
    describe(hwnd(window), foreground)
}

pub(crate) fn post_close(window: WindowHandle) -> Result<()> {
    // SAFETY: posts a message by handle value; an invalid handle is an error return.
    unsafe { PostMessageW(Some(hwnd(window)), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        .map_err(|e| win_err("PostMessage(WM_CLOSE)", e))
}

pub(crate) fn screen_size() -> Option<(u32, u32)> {
    let _dpi = DpiScope::enter();
    // SAFETY: argument-only queries of system metrics.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

/// Mirrors the leading fields of `RTL_OSVERSIONINFOW`.
#[repr(C)]
struct OsVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform_id: u32,
    csd_version: [u16; 128],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    /// Unlike GetVersionEx this reports the real version regardless of the
    /// host executable's compatibility manifest.
    fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
}

pub(crate) fn os_version() -> String {
    let mut info = OsVersionInfo {
        size: size_of::<OsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd_version: [0; 128],
    };
    // SAFETY: `info` has the layout of RTL_OSVERSIONINFOW with its size field
    // set, and is valid for writes for the duration of the call.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 {
        format!("Windows {}.{}.{}", info.major, info.minor, info.build)
    } else {
        format!("Windows (version query failed with status {status:#x})")
    }
}
