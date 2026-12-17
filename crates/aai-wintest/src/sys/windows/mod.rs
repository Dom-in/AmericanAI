//! Windows implementation of the platform layer.

mod capture;
mod eventlog;
mod input;
mod monitor;
mod process;
mod uia;
mod window;

pub(crate) use capture::{capture_screen, capture_window};
pub(crate) use eventlog::read_crash_event_xml;
pub(crate) use input::{post_click, post_key, post_text, send_click, send_key, send_text};
pub(crate) use monitor::read_counters;
pub(crate) use process::{Spawned, process_is_running, spawn};
pub(crate) use uia::{uia_act, uia_find, uia_walk};
pub(crate) use window::{enum_windows, os_version, post_close, screen_size, window_info};

use crate::error::WinTestError;
use crate::types::WindowHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

/// An owned kernel handle, closed on drop.
#[derive(Debug)]
pub(crate) struct Handle(HANDLE);

impl Handle {
    pub fn new(raw: HANDLE) -> Self {
        Self(raw)
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by a successful Win32 call, is owned
        // exclusively by this value and is closed exactly once, here.
        if let Err(e) = unsafe { CloseHandle(self.0) } {
            tracing::warn!(error = %e, "CloseHandle failed");
        }
    }
}

// SAFETY: a kernel handle is a process-wide identifier; the kernel objects
// used here (process, thread, job, snapshot) may be used from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above - the kernel serialises access to the underlying object.
unsafe impl Sync for Handle {}

pub(crate) fn win_err(op: &'static str, e: windows::core::Error) -> WinTestError {
    WinTestError::Windows {
        op,
        message: format!("{} ({:#010x})", e.message(), e.code().0),
    }
}

/// The calling thread's last Win32 error, for APIs that report failure through
/// a return value.
pub(crate) fn last_err(op: &'static str) -> WinTestError {
    win_err(op, windows::core::Error::from_thread())
}

pub(crate) fn hwnd(h: WindowHandle) -> HWND {
    HWND(h.0 as *mut core::ffi::c_void)
}

pub(crate) fn handle_of(h: HWND) -> WindowHandle {
    WindowHandle(h.0 as isize)
}

/// Switches the calling thread to per-monitor-v2 DPI awareness and restores
/// the previous context on drop, so window rectangles and captures are in
/// physical pixels whatever the host process declared.
pub(crate) struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    pub fn enter() -> Self {
        // SAFETY: plain call that changes only this thread's DPI context. A
        // null return means the request was rejected (pre-1703 Windows); the
        // thread then simply keeps its current context.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: restores the context this thread had before `enter`.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}
