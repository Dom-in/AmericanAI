//! The tray icon, shown only while the window is hidden and work goes on.
//!
//! The icon is created the first time it is needed and then shown or hidden;
//! the window is never hidden without it (see [`super::go_background`]).

use serde::{Deserialize, Serialize};
use tauri::menu::{MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

const OPEN: &str = "lifecycle-open";
const STATUS: &str = "lifecycle-status";
const PAUSE: &str = "lifecycle-pause";
const STOP: &str = "lifecycle-stop";
const QUIT: &str = "lifecycle-quit";

/// The menu in the owner's language. The webview holds the translations and
/// sends them at start and on a language change; English until then.
/// `{n}` in `working` is the number of employees working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayTexts {
    pub open: String,
    pub working: String,
    pub idle: String,
    pub pause: String,
    pub resume: String,
    pub stop: String,
    pub stopped: String,
    pub quit: String,
    pub stop_and_quit: String,
    /// The reason recorded with a pause made from the tray.
    pub pause_reason: String,
}

impl Default for TrayTexts {
    fn default() -> Self {
        let s = str::to_string;
        Self {
            open: s("Open AmericanAI"),
            working: s("Working now: {n}"),
            idle: s("Nobody is working"),
            pause: s("Pause all work"),
            resume: s("Continue the paused work"),
            stop: s("Emergency stop"),
            stopped: s("Emergency stop is on"),
            quit: s("Quit"),
            stop_and_quit: s("Stop the work and quit"),
            pause_reason: s("Paused from the tray menu"),
        }
    }
}

impl TrayTexts {
    const MAX_CHARS: usize = 120;

    /// Every text present, short and on one line.
    pub fn valid(&self) -> bool {
        [
            &self.open,
            &self.working,
            &self.idle,
            &self.pause,
            &self.resume,
            &self.stop,
            &self.stopped,
            &self.quit,
            &self.stop_and_quit,
            &self.pause_reason,
        ]
        .iter()
        .all(|t| {
            !t.trim().is_empty()
                && t.chars().count() <= Self::MAX_CHARS
                && !t.chars().any(char::is_control)
        }) && self.working.contains("{n}")
    }
}

/// What the tray shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayFacts {
    /// Employees working plus chat replies being written.
    pub working: usize,
    pub stopped: bool,
    /// Work was paused from this menu and is still paused.
    pub paused: bool,
    /// The app lock is on: pausing needs a signed-in person.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayView {
    pub status: String,
    pub tooltip: String,
    pub pause: String,
    pub pause_enabled: bool,
    pub stop: String,
    pub stop_enabled: bool,
    pub quit: String,
}

pub fn view(facts: TrayFacts, texts: &TrayTexts) -> TrayView {
    let status = if facts.stopped {
        texts.stopped.clone()
    } else if facts.working > 0 {
        texts.working.replace("{n}", &facts.working.to_string())
    } else {
        texts.idle.clone()
    };
    TrayView {
        tooltip: format!("AmericanAI: {status}"),
        status,
        pause: if facts.paused {
            texts.resume.clone()
        } else {
            texts.pause.clone()
        },
        pause_enabled: !facts.locked && !facts.stopped,
        stop: if facts.stopped {
            texts.stopped.clone()
        } else {
            texts.stop.clone()
        },
        // Stopping works on a locked app too; releasing happens in the window.
        stop_enabled: !facts.stopped,
        quit: if facts.working > 0 {
            texts.stop_and_quit.clone()
        } else {
            texts.quit.clone()
        },
    }
}

pub struct Tray {
    icon: TrayIcon<Wry>,
    open: MenuItem<Wry>,
    status: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    stop: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    shown: Option<TrayView>,
}

impl Tray {
    pub fn create(app: &AppHandle) -> tauri::Result<Self> {
        let item = |id: &str, enabled: bool| MenuItem::with_id(app, id, "", enabled, None::<&str>);
        let (status, open) = (item(STATUS, false)?, item(OPEN, true)?);
        let (pause, stop, quit) = (item(PAUSE, true)?, item(STOP, true)?, item(QUIT, true)?);
        let menu = MenuBuilder::new(app)
            .item(&status)
            .separator()
            .item(&open)
            .item(&pause)
            .item(&stop)
            .separator()
            .item(&quit)
            .build()?;
        let mut builder = TrayIconBuilder::with_id("americanai")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id().as_ref() {
                OPEN => super::show_window(app),
                PAUSE => super::toggle_pause(app),
                STOP => super::emergency_stop(app),
                QUIT => super::quit_from_tray(app),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    super::show_window(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }
        Ok(Self {
            icon: builder.build(app)?,
            open,
            status,
            pause,
            stop,
            quit,
            shown: None,
        })
    }

    pub fn set_visible(&self, visible: bool) -> tauri::Result<()> {
        self.icon.set_visible(visible)
    }

    pub fn update(&mut self, facts: TrayFacts, texts: &TrayTexts) -> tauri::Result<()> {
        self.open.set_text(&texts.open)?;
        let v = view(facts, texts);
        if self.shown.as_ref() == Some(&v) {
            return Ok(());
        }
        self.status.set_text(&v.status)?;
        self.icon.set_tooltip(Some(&v.tooltip))?;
        self.pause.set_text(&v.pause)?;
        self.pause.set_enabled(v.pause_enabled)?;
        self.stop.set_text(&v.stop)?;
        self.stop.set_enabled(v.stop_enabled)?;
        self.quit.set_text(&v.quit)?;
        self.shown = Some(v);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKING: TrayFacts = TrayFacts {
        working: 2,
        stopped: false,
        paused: false,
        locked: false,
    };

    #[test]
    fn the_menu_says_how_many_are_working_and_what_quit_does() {
        let t = TrayTexts::default();
        let v = view(WORKING, &t);
        assert_eq!(v.status, "Working now: 2");
        assert_eq!(v.tooltip, "AmericanAI: Working now: 2");
        assert_eq!(v.quit, "Stop the work and quit");
        assert!(v.pause_enabled && v.stop_enabled);

        let v = view(
            TrayFacts {
                working: 0,
                ..WORKING
            },
            &t,
        );
        assert_eq!(v.status, "Nobody is working");
        assert_eq!(v.quit, "Quit");
    }

    #[test]
    fn the_emergency_stop_works_while_locked_and_pausing_does_not() {
        let v = view(
            TrayFacts {
                locked: true,
                ..WORKING
            },
            &TrayTexts::default(),
        );
        assert!(v.stop_enabled);
        assert!(!v.pause_enabled);
    }

    #[test]
    fn once_stopped_the_menu_says_so_and_offers_no_release() {
        let v = view(
            TrayFacts {
                stopped: true,
                ..WORKING
            },
            &TrayTexts::default(),
        );
        assert_eq!(v.status, "Emergency stop is on");
        assert!(!v.stop_enabled && !v.pause_enabled);
    }

    #[test]
    fn a_pause_from_the_menu_turns_into_continue() {
        let v = view(
            TrayFacts {
                paused: true,
                ..WORKING
            },
            &TrayTexts::default(),
        );
        assert_eq!(v.pause, "Continue the paused work");
    }

    #[test]
    fn texts_from_the_window_are_checked() {
        let good = TrayTexts::default();
        assert!(good.valid());
        let bad = |f: fn(&mut TrayTexts)| {
            let mut t = TrayTexts::default();
            f(&mut t);
            !t.valid()
        };
        assert!(bad(|t| t.open = " ".into()));
        assert!(bad(|t| t.working = "Working".into()));
        assert!(bad(|t| t.quit = "x".repeat(200)));
        assert!(bad(|t| t.stop = "a\nb".into()));
    }
}
