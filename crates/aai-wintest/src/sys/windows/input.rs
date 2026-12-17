//! Window-message input (non-disruptive) and `SendInput` (disruptive).

use super::{hwnd, last_err, win_err};
use crate::error::{Result, WinTestError};
use crate::input::MouseButton;
use crate::types::WindowHandle;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, PostMessageW, SetCursorPos, SetForegroundWindow, WM_CHAR, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN,
    WM_RBUTTONUP,
};

fn post(target: HWND, message: u32, w: usize, l: isize) -> Result<()> {
    // SAFETY: posts by handle value with plain integer parameters; an invalid
    // handle produces an error return.
    unsafe { PostMessageW(Some(target), message, WPARAM(w), LPARAM(l)) }
        .map_err(|e| win_err("PostMessage", e))
}

pub(crate) fn post_text(target: WindowHandle, text: &str) -> Result<()> {
    for unit in text.encode_utf16() {
        post(hwnd(target), WM_CHAR, unit as usize, 1)?;
    }
    Ok(())
}

pub(crate) fn post_key(target: WindowHandle, virtual_key: u16) -> Result<()> {
    post(hwnd(target), WM_KEYDOWN, virtual_key as usize, 1)?;
    // Bits 30 and 31: previous key state down, transition up.
    post(
        hwnd(target),
        WM_KEYUP,
        virtual_key as usize,
        0xC000_0001u32 as i32 as isize,
    )
}

pub(crate) fn post_click(target: WindowHandle, x: i32, y: i32, button: MouseButton) -> Result<()> {
    const MK_LBUTTON: usize = 0x1;
    const MK_RBUTTON: usize = 0x2;
    const MK_MBUTTON: usize = 0x10;
    let (down, up, held) = match button {
        MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON),
        MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON),
        MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, MK_MBUTTON),
    };
    let position = (((y as u32) & 0xFFFF) << 16 | ((x as u32) & 0xFFFF)) as i32 as isize;
    post(hwnd(target), down, held, position)?;
    post(hwnd(target), up, 0, position)
}

fn bring_to_foreground(window: HWND) -> Result<()> {
    // SAFETY: handle-by-value calls with no pointers.
    unsafe {
        if GetForegroundWindow() == window {
            return Ok(());
        }
        if SetForegroundWindow(window).as_bool() && GetForegroundWindow() == window {
            return Ok(());
        }
    }
    Err(WinTestError::Windows {
        op: "SetForegroundWindow",
        message: "Windows refused to bring the target window to the foreground (foreground lock); \
                  real input would go to another application, so nothing was sent"
            .into(),
    })
}

fn send(inputs: &[INPUT]) -> Result<()> {
    // SAFETY: `inputs` is a valid slice of initialised INPUT structures and
    // the size passed is the size of one element.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(last_err("SendInput"));
    }
    Ok(())
}

fn key(virtual_key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(virtual_key),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub(crate) fn send_text(window: WindowHandle, text: &str) -> Result<()> {
    bring_to_foreground(hwnd(window))?;
    let inputs: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|unit| {
            [
                key(0, unit, KEYEVENTF_UNICODE),
                key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]
        })
        .collect();
    if inputs.is_empty() {
        Ok(())
    } else {
        send(&inputs)
    }
}

pub(crate) fn send_key(window: WindowHandle, virtual_key: u16) -> Result<()> {
    bring_to_foreground(hwnd(window))?;
    send(&[
        key(virtual_key, 0, KEYBD_EVENT_FLAGS(0)),
        key(virtual_key, 0, KEYEVENTF_KEYUP),
    ])
}

pub(crate) fn send_click(window: WindowHandle, x: i32, y: i32, button: MouseButton) -> Result<()> {
    let target = hwnd(window);
    bring_to_foreground(target)?;
    let mut point = POINT { x, y };
    let _dpi = super::DpiScope::enter();
    // SAFETY: `point` is valid for reads and writes for the call.
    if !unsafe { ClientToScreen(target, &mut point) }.as_bool() {
        return Err(last_err("ClientToScreen"));
    }
    // SAFETY: integer arguments only.
    unsafe { SetCursorPos(point.x, point.y) }.map_err(|e| win_err("SetCursorPos", e))?;
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    send(&[mouse(down), mouse(up)])
}
