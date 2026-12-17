//! Keyboard and mouse input for applications without accessibility support
//! (custom-drawn UIs, most games). **Prefer [`crate::uia`]** whenever the
//! application exposes UI Automation elements.
//!
//! Two families, with very different side effects:
//!
//! * `post_*` put window messages (`WM_CHAR`, `WM_KEYDOWN`, `WM_LBUTTONDOWN`)
//!   straight into one window's queue. The real mouse and keyboard are not
//!   touched and the window may be in the background. Works for classic
//!   message-driven controls; **ignored** by applications that read raw
//!   input, DirectInput or XInput, i.e. most games. Caveat: a control that
//!   takes the keyboard focus when clicked (every standard button) activates
//!   its window on `post_click`, and Windows brings that window to the
//!   foreground if the application holds foreground rights - so `post_click`
//!   is only *usually* invisible to the user; `post_text` and `post_key`
//!   never change focus.
//! * `send_*` use `SendInput`: genuine system-wide input, as if the user had
//!   moved the mouse and typed. Works with almost everything, but is
//!   **disruptive**: the target window is brought to the foreground, the real
//!   pointer moves, and anything the user types at the same moment is
//!   interleaved. Use only on a machine or session dedicated to the test.
//!   Blocked by Windows for elevated targets (UIPI) and on the secure desktop.

use crate::error::Result;
use crate::sys;
use crate::types::WindowHandle;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Common virtual-key codes for [`post_key`] / [`send_key`].
pub mod vk {
    pub const BACKSPACE: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const ENTER: u16 = 0x0D;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const DELETE: u16 = 0x2E;
    pub const F1: u16 = 0x70;
}

/// Post the characters of `text` to one window (usually a child control, see
/// [`crate::uia::UiElement::native_window`]) as `WM_CHAR` messages.
/// Non-disruptive; returns once the messages are queued.
pub fn post_text(target: WindowHandle, text: &str) -> Result<()> {
    sys::post_text(target, text)
}

/// Post a key press and release (`WM_KEYDOWN` + `WM_KEYUP`) to one window.
/// Non-disruptive.
pub fn post_key(target: WindowHandle, virtual_key: u16) -> Result<()> {
    sys::post_key(target, virtual_key)
}

/// Post a mouse click at client coordinates of `target`. The real pointer
/// does not move, but the clicked control may take the focus and thereby
/// activate its window (see the module documentation).
pub fn post_click(target: WindowHandle, x: i32, y: i32, button: MouseButton) -> Result<()> {
    sys::post_click(target, x, y, button)
}

/// **Disruptive.** Bring `window` to the foreground and type `text` with real
/// keyboard input.
pub fn send_text(window: WindowHandle, text: &str) -> Result<()> {
    sys::send_text(window, text)
}

/// **Disruptive.** Bring `window` to the foreground and press one key.
pub fn send_key(window: WindowHandle, virtual_key: u16) -> Result<()> {
    sys::send_key(window, virtual_key)
}

/// **Disruptive.** Bring `window` to the foreground, move the real pointer to
/// client coordinates (`x`, `y`) of that window and click.
pub fn send_click(window: WindowHandle, x: i32, y: i32, button: MouseButton) -> Result<()> {
    sys::send_click(window, x, y, button)
}
