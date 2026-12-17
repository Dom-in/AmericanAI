//! Top-level window inspection.
//!
//! All coordinates are physical pixels: the implementation switches the
//! calling thread to per-monitor-v2 DPI awareness for the duration of each
//! query, so results do not depend on whether the host process declared DPI
//! awareness, and they line up with screenshots and UI Automation bounds.

use crate::error::{Result, WinTestError};
use crate::sys;
use crate::types::{Deadline, Rect, WindowHandle};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub handle: WindowHandle,
    pub pid: u32,
    pub title: String,
    pub class_name: String,
    /// Outer window rectangle in screen coordinates (includes the invisible
    /// resize border Windows 10/11 add around framed windows).
    pub bounds: Rect,
    /// Client area in screen coordinates.
    pub client_bounds: Rect,
    pub visible: bool,
    pub minimized: bool,
    pub foreground: bool,
    /// Owned windows are dialogs/tool popups of another window.
    pub owned: bool,
    /// DPI of the monitor the window is on (96 = 100 %).
    pub dpi: u32,
}

/// Filter for [`find`] and [`wait_for`]. Unset fields match anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowQuery {
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub title_equals: Option<String>,
    /// Case-insensitive substring of the title.
    #[serde(default)]
    pub title_contains: Option<String>,
    #[serde(default)]
    pub class_name: Option<String>,
    /// Include hidden windows (default: visible only).
    #[serde(default)]
    pub include_hidden: bool,
}

impl WindowQuery {
    pub fn for_pid(pid: u32) -> Self {
        Self {
            pid: Some(pid),
            ..Self::default()
        }
    }

    pub fn title_contains(mut self, s: impl Into<String>) -> Self {
        self.title_contains = Some(s.into());
        self
    }

    pub fn class_name(mut self, s: impl Into<String>) -> Self {
        self.class_name = Some(s.into());
        self
    }

    pub fn matches(&self, w: &WindowInfo) -> bool {
        self.pid.is_none_or(|p| p == w.pid)
            && (self.include_hidden || w.visible)
            && self.title_equals.as_ref().is_none_or(|t| *t == w.title)
            && self
                .title_contains
                .as_ref()
                .is_none_or(|t| w.title.to_lowercase().contains(&t.to_lowercase()))
            && self
                .class_name
                .as_ref()
                .is_none_or(|c| c.eq_ignore_ascii_case(&w.class_name))
    }

    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(p) = self.pid {
            parts.push(format!("pid {p}"));
        }
        if let Some(t) = &self.title_equals {
            parts.push(format!("title {t:?}"));
        }
        if let Some(t) = &self.title_contains {
            parts.push(format!("title containing {t:?}"));
        }
        if let Some(c) = &self.class_name {
            parts.push(format!("class {c:?}"));
        }
        if parts.is_empty() {
            "any window".into()
        } else {
            format!("a window with {}", parts.join(", "))
        }
    }
}

/// Every top-level window on the current desktop, in Z order (topmost first).
pub fn list_top_level() -> Result<Vec<WindowInfo>> {
    sys::enum_windows()
}

/// Top-level windows (visible or not) belonging to one process.
pub fn windows_of_process(pid: u32) -> Result<Vec<WindowInfo>> {
    Ok(list_top_level()?
        .into_iter()
        .filter(|w| w.pid == pid)
        .collect())
}

/// Windows matching the query, in Z order.
pub fn find(query: &WindowQuery) -> Result<Vec<WindowInfo>> {
    Ok(list_top_level()?
        .into_iter()
        .filter(|w| query.matches(w))
        .collect())
}

/// Wait until a window matching the query exists.
pub fn wait_for(query: &WindowQuery, timeout: Duration) -> Result<WindowInfo> {
    wait_for_until(query, &Deadline::after(timeout))
}

pub(crate) fn wait_for_until(query: &WindowQuery, deadline: &Deadline) -> Result<WindowInfo> {
    deadline.poll(&query.describe(), Duration::from_millis(50), || {
        Ok(find(query)?.into_iter().next())
    })
}

/// Fresh information about one window; `NotFound` if it no longer exists.
pub fn info(handle: WindowHandle) -> Result<WindowInfo> {
    sys::window_info(handle)?
        .ok_or_else(|| WinTestError::NotFound(format!("window {:#x}", handle.0)))
}

/// Post `WM_CLOSE` to a window (the same request as clicking its close
/// button). Returns as soon as the message is queued.
pub fn request_close(handle: WindowHandle) -> Result<()> {
    sys::post_close(handle)
}

/// The window a user would call "the application": visible, unowned and with
/// a non-empty area, preferring one that has a title.
pub(crate) fn main_window_of(windows: &[WindowInfo]) -> Option<WindowInfo> {
    let candidates = || {
        windows
            .iter()
            .filter(|w| w.visible && !w.owned && !w.bounds.is_empty())
    };
    candidates()
        .find(|w| !w.title.is_empty())
        .or_else(|| candidates().next())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(title: &str, class: &str, visible: bool, owned: bool) -> WindowInfo {
        WindowInfo {
            handle: WindowHandle(1),
            pid: 7,
            title: title.into(),
            class_name: class.into(),
            bounds: Rect::new(0, 0, 100, 50),
            client_bounds: Rect::new(2, 20, 98, 48),
            visible,
            minimized: false,
            foreground: false,
            owned,
            dpi: 96,
        }
    }

    #[test]
    fn query_matches_title_class_pid_and_visibility() {
        let w = win("Invoice Editor - draft", "MainFrame", true, false);
        assert!(
            WindowQuery::for_pid(7)
                .title_contains("invoice")
                .matches(&w)
        );
        assert!(WindowQuery::default().class_name("mainframe").matches(&w));
        assert!(!WindowQuery::for_pid(8).matches(&w));
        assert!(!WindowQuery::default().title_contains("report").matches(&w));
        let hidden = win("x", "c", false, false);
        assert!(!WindowQuery::default().matches(&hidden));
        assert!(
            WindowQuery {
                include_hidden: true,
                ..Default::default()
            }
            .matches(&hidden)
        );
    }

    #[test]
    fn main_window_skips_hidden_and_owned_windows_and_prefers_titled() {
        let ws = vec![
            win("hidden helper", "h", false, false),
            win("dialog", "d", true, true),
            win("", "untitled", true, false),
            win("Main", "m", true, false),
        ];
        assert_eq!(main_window_of(&ws).unwrap().title, "Main");
        assert_eq!(main_window_of(&ws[..3]).unwrap().class_name, "untitled");
        assert!(main_window_of(&ws[..2]).is_none());
    }
}
