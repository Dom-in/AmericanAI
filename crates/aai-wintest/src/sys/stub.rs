//! Non-Windows implementation: the crate compiles, and every operation that
//! needs the operating system reports [`WinTestError::Unsupported`].

use super::WalkedTree;
use crate::capture::Image;
use crate::error::{Result, WinTestError};
use crate::input::MouseButton;
use crate::monitor::RawCounters;
use crate::process::LaunchSpec;
use crate::selector::Selector;
use crate::types::{Rect, WindowHandle};
use crate::uia::{ActOutcome, Route, UiAction, UiElement};
use crate::window::WindowInfo;
use chrono::{DateTime, Utc};
use std::process::{ChildStderr, ChildStdout};
use std::time::Duration;

const WHY: &str = "Windows application automation";

fn unsupported<T>() -> Result<T> {
    Err(WinTestError::Unsupported(WHY))
}

/// Never constructed off Windows: [`spawn`] always fails.
#[derive(Debug)]
pub(crate) struct Spawned(std::convert::Infallible);

impl Spawned {
    pub fn pid(&self) -> u32 {
        match self.0 {}
    }

    pub fn wait(&self, _timeout: Duration) -> Result<Option<u32>> {
        match self.0 {}
    }

    pub fn job_pids(&self) -> Result<Vec<u32>> {
        match self.0 {}
    }

    pub fn kill_job(&self, _exit_code: u32) -> Result<()> {
        match self.0 {}
    }
}

pub(crate) fn spawn(
    _spec: &LaunchSpec,
) -> Result<(Spawned, Option<ChildStdout>, Option<ChildStderr>)> {
    unsupported()
}

pub(crate) fn process_is_running(_pid: u32) -> Result<bool> {
    unsupported()
}

pub(crate) fn enum_windows() -> Result<Vec<WindowInfo>> {
    unsupported()
}

pub(crate) fn window_info(_window: WindowHandle) -> Result<Option<WindowInfo>> {
    unsupported()
}

pub(crate) fn post_close(_window: WindowHandle) -> Result<()> {
    unsupported()
}

pub(crate) fn uia_walk(
    _window: WindowHandle,
    _max_depth: usize,
    _max_nodes: usize,
) -> Result<WalkedTree> {
    unsupported()
}

pub(crate) fn uia_find(_window: WindowHandle, _selector: &Selector) -> Result<Vec<UiElement>> {
    unsupported()
}

pub(crate) fn uia_act(
    _window: WindowHandle,
    _selector: &Selector,
    _action: UiAction,
    _route: Route,
) -> Result<ActOutcome> {
    unsupported()
}

pub(crate) fn capture_window(_window: WindowHandle) -> Result<Image> {
    unsupported()
}

pub(crate) fn capture_screen(_area: Rect) -> Result<Image> {
    unsupported()
}

pub(crate) fn read_counters(_pid: u32) -> Result<RawCounters> {
    unsupported()
}

pub(crate) fn read_crash_event_xml(_since: DateTime<Utc>) -> Result<Vec<String>> {
    unsupported()
}

pub(crate) fn post_text(_target: WindowHandle, _text: &str) -> Result<()> {
    unsupported()
}

pub(crate) fn post_key(_target: WindowHandle, _virtual_key: u16) -> Result<()> {
    unsupported()
}

pub(crate) fn post_click(
    _target: WindowHandle,
    _x: i32,
    _y: i32,
    _button: MouseButton,
) -> Result<()> {
    unsupported()
}

pub(crate) fn send_text(_window: WindowHandle, _text: &str) -> Result<()> {
    unsupported()
}

pub(crate) fn send_key(_window: WindowHandle, _virtual_key: u16) -> Result<()> {
    unsupported()
}

pub(crate) fn send_click(
    _window: WindowHandle,
    _x: i32,
    _y: i32,
    _button: MouseButton,
) -> Result<()> {
    unsupported()
}

/// Operating system description for the test environment record.
pub(crate) fn os_version() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn screen_size() -> Option<(u32, u32)> {
    None
}
