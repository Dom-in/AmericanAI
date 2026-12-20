//! Startup failures the user must see.
//!
//! When the data folder or the database cannot be opened there is no backend
//! for the window to talk to, so the failure is shown in a native message box
//! (no webview involved) with the reason and the data folder, then the
//! process exits.

use std::path::Path;

/// Text shown to the user: what failed, why, where the data lives, what to try.
pub fn message(what: &str, reason: &str, data_dir: &Path) -> String {
    format!(
        "{what}\n\nReason: {reason}\n\nData folder: {}\n\nAmericanAI cannot start without its data. Check that the folder exists, that you may write to it, \
         that the disk is not full and that no other copy of AmericanAI is using it. Details are in the logs folder inside the data folder. \
         After {} failed starts in a row a recovery window opens instead, with your backups and the log.",
        data_dir.display(),
        aai_app::recovery::starts::FAILED_STARTS_LIMIT
    )
}

/// Show the failure and end the process.
pub fn fail(what: &str, reason: &str, data_dir: &Path) -> ! {
    let text = message(what, reason, data_dir);
    eprintln!("AmericanAI could not start.\n{text}");
    show("AmericanAI could not start", &text);
    std::process::exit(1);
}

#[cfg(windows)]
fn show(title: &str, text: &str) {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    const MB_OK: u32 = 0x0000_0000;
    const MB_ICONERROR: u32 = 0x0000_0010;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (text, title) = (wide(text), wide(title));
    // SAFETY: both pointers are NUL-terminated UTF-16 buffers that outlive the
    // call; a null owner window is valid and makes the box top-level.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn show(_title: &str, _text: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_reason_and_the_data_folder() {
        let text = message(
            "The application database could not be opened.",
            "storage error: unable to open database file",
            Path::new("C:/data/aai"),
        );
        assert!(text.contains("unable to open database file"));
        assert!(text.contains("C:/data/aai") || text.contains("C:\\data\\aai"));
    }
}
