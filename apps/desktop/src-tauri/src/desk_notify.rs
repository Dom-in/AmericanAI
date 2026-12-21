//! Desktop toasts: the parts that need Tauri.
//!
//! * [`TauriSink`] shows aai-notify toasts with tauri-plugin-notification
//!   (raised from Rust, so the webview has no notification permission) and
//!   draws the taskbar overlay badge.
//! * [`NotifyState`] is managed next to `AppState`; the main window's focus
//!   and the open screen (`commands::notify::notify_focus`) feed its policy.

use aai_app::AppCore;
use aai_app::desktop_notify::DesktopNotifier;
use aai_notify::{BadgeSuggestion, NotificationSink, NotifyError, NotifyResult, Toast};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// How often held toasts are flushed and the needs-attention list is read.
const NOTIFY_TICK: Duration = Duration::from_secs(30);
/// A click on a toast cannot be observed on every desktop; when the window
/// gains focus this soon after a toast, it opens that toast's screen.
const CLICK_WINDOW: Duration = Duration::from_secs(60);
/// Webview event: open this route (the last toast's screen).
pub const NAVIGATE_EVENT: &str = "aai://navigate";

pub struct NotifyState {
    pub notifier: DesktopNotifier,
    sink: Arc<TauriSink>,
}

/// Build the notifier, start its pump and hand it to Tauri.
pub fn start(app: &tauri::App, core: &AppCore) {
    let sink = Arc::new(TauriSink {
        app: app.handle().clone(),
        last_route: Mutex::new(None),
    });
    let notifier = tauri::async_runtime::block_on(DesktopNotifier::open(
        core.db.clone(),
        sink.clone() as Arc<dyn NotificationSink>,
    ));
    let pump = notifier.clone();
    let c = core.clone();
    tauri::async_runtime::block_on(async move {
        c.spawn_desktop_notifier(pump, NOTIFY_TICK);
    });
    app.manage(NotifyState { notifier, sink });
}

/// The main window gained or lost focus.
pub fn window_focused(app: &AppHandle, focused: bool) {
    let Some(state) = app.try_state::<NotifyState>() else {
        return;
    };
    state.notifier.set_window_focused(focused);
    if focused
        && let Some(route) = state.sink.take_recent_route()
        && let Err(e) = app.emit(NAVIGATE_EVENT, route)
    {
        tracing::warn!(error = %e, "could not open the screen of the last notification");
    }
}

pub struct TauriSink {
    app: AppHandle,
    last_route: Mutex<Option<(String, Instant)>>,
}

impl TauriSink {
    fn take_recent_route(&self) -> Option<String> {
        let mut last = self
            .last_route
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match last.take() {
            Some((route, at)) if at.elapsed() <= CLICK_WINDOW => Some(route),
            _ => None,
        }
    }
}

/// The system's own notification sound, or none. On Windows a toast without a
/// sound name is shown silently; "Default" is the sound set in Windows.
fn sound_name(sound: bool) -> Option<&'static str> {
    sound.then_some("Default")
}

impl NotificationSink for TauriSink {
    fn show(&self, toast: &Toast) -> NotifyResult<()> {
        use tauri_plugin_notification::NotificationExt;
        let mut notification = self
            .app
            .notification()
            .builder()
            .title(&toast.title)
            .body(&toast.body);
        if let Some(name) = sound_name(toast.sound) {
            notification = notification.sound(name);
        }
        notification
            .show()
            .map_err(|e| NotifyError::Sink(e.to_string()))?;
        if let Some(route) = toast.link.route() {
            *self
                .last_route
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some((route, Instant::now()));
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn set_badge(&self, badge: &BadgeSuggestion) -> NotifyResult<()> {
        let window = self
            .app
            .get_webview_window("main")
            .ok_or_else(|| NotifyError::Sink("the main window is not open".into()))?;
        let icon = badge
            .overlay
            .as_deref()
            .map(|text| tauri::image::Image::new_owned(badge_pixels(text, badge.critical), 16, 16));
        window
            .set_overlay_icon(icon)
            .map_err(|e| NotifyError::Sink(e.to_string()))
    }

    #[cfg(not(target_os = "windows"))]
    fn set_badge(&self, _badge: &BadgeSuggestion) -> NotifyResult<()> {
        Err(NotifyError::Sink(
            "the taskbar badge is drawn on Windows only".into(),
        ))
    }
}

/// 3x5 glyphs for the overlay text ("1".."9", "9+", "!"), one row per byte.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        '+' => [0, 2, 7, 2, 0],
        _ => [2, 2, 2, 0, 2],
    }
}

/// A 16x16 RGBA disc with `text` in white, glyphs drawn at twice their size.
pub(crate) fn badge_pixels(text: &str, critical: bool) -> Vec<u8> {
    let fill: [u8; 4] = if critical {
        [0xC6, 0x28, 0x28, 0xFF]
    } else {
        [0x1F, 0x5F, 0xBF, 0xFF]
    };
    let mut px = vec![0u8; 16 * 16 * 4];
    for y in 0..16i32 {
        for x in 0..16i32 {
            let (dx, dy) = (2 * x - 15, 2 * y - 15);
            if dx * dx + dy * dy <= 16 * 16 {
                let i = ((y * 16 + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&fill);
            }
        }
    }
    let chars: Vec<char> = text.chars().take(2).collect();
    let width = chars.len() * 6 + chars.len().saturating_sub(1);
    let mut left = (16 - width.min(16)) / 2;
    for c in chars {
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..3 {
                if bits & (4 >> col) == 0 {
                    continue;
                }
                for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let x = left + col * 2 + sx;
                    let y = 3 + row * 2 + sy;
                    if x < 16 && y < 16 {
                        let i = (y * 16 + x) * 4;
                        px[i..i + 4].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
                    }
                }
            }
        }
        left += 7;
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_toast_with_a_sound_names_one() {
        assert_eq!(sound_name(true), Some("Default"));
        assert_eq!(sound_name(false), None);
    }

    #[test]
    fn the_badge_is_a_disc_with_white_text() {
        let px = badge_pixels("9+", false);
        assert_eq!(px.len(), 16 * 16 * 4);
        let white = px.chunks(4).filter(|p| *p == [0xFF; 4]).count();
        assert!(white > 20, "the text is drawn");
        assert_eq!(&px[0..4], &[0, 0, 0, 0], "the corner is transparent");
        let critical = badge_pixels("!", true);
        assert_eq!(
            &critical[(8 * 16 + 1) * 4..(8 * 16 + 1) * 4 + 4],
            &[0xC6, 0x28, 0x28, 0xFF]
        );
    }
}
