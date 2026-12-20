//! What the window's close button does. Pure: the caller reads the state and
//! carries out the step.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The owner's standing answer to "work is still running". Only set when
/// they ticked "remember", or chose it in Settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnClose {
    #[default]
    Ask,
    /// Keep working behind the tray icon.
    Background,
    /// Stop the work after its current step, then quit.
    StopAndQuit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseStep {
    /// Nothing is running: the window just closes.
    CloseNow,
    /// Show the question.
    Ask,
    Background,
    StopAndQuit,
    /// The work is already being stopped: show how far that is.
    ShowStopping,
    /// The question was asked and the window never showed it (the page did
    /// not load, or hangs). Stop the work, then quit whatever the page does,
    /// so the app can always be closed.
    StopAndQuitUnanswered,
}

/// How long the window has to show the question before a second press on the
/// close button counts as the answer.
pub const ANSWER_GRACE: Duration = Duration::from_secs(3);

/// The question, once asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    pub ago: Duration,
    /// The page said it is showing the question.
    pub seen: bool,
}

pub fn on_close_request(
    busy: bool,
    stopping: bool,
    pref: OnClose,
    asked: Option<Asked>,
) -> CloseStep {
    if !busy {
        return CloseStep::CloseNow;
    }
    if asked.is_some_and(|a| !a.seen && a.ago >= ANSWER_GRACE) {
        return CloseStep::StopAndQuitUnanswered;
    }
    if stopping {
        return CloseStep::ShowStopping;
    }
    match pref {
        OnClose::Ask => CloseStep::Ask,
        OnClose::Background => CloseStep::Background,
        OnClose::StopAndQuit => CloseStep::StopAndQuit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [OnClose; 3] = [OnClose::Ask, OnClose::Background, OnClose::StopAndQuit];

    #[test]
    fn with_nothing_running_the_window_just_closes() {
        for pref in ALL {
            assert_eq!(
                on_close_request(false, false, pref, None),
                CloseStep::CloseNow
            );
        }
    }

    #[test]
    fn with_work_running_it_asks_unless_the_owner_chose_before() {
        assert_eq!(OnClose::default(), OnClose::Ask);
        assert_eq!(
            on_close_request(true, false, OnClose::Ask, None),
            CloseStep::Ask
        );
        assert_eq!(
            on_close_request(true, false, OnClose::Background, None),
            CloseStep::Background
        );
        assert_eq!(
            on_close_request(true, false, OnClose::StopAndQuit, None),
            CloseStep::StopAndQuit
        );
    }

    #[test]
    fn pressing_close_again_while_stopping_shows_the_progress() {
        for pref in ALL {
            assert_eq!(
                on_close_request(true, true, pref, None),
                CloseStep::ShowStopping
            );
        }
    }

    #[test]
    fn a_page_that_never_shows_the_question_cannot_keep_the_app_open() {
        let asked = |secs, seen| {
            Some(Asked {
                ago: Duration::from_secs(secs),
                seen,
            })
        };
        // A double click is not an answer.
        assert_eq!(
            on_close_request(true, false, OnClose::Ask, asked(1, false)),
            CloseStep::Ask
        );
        assert_eq!(
            on_close_request(true, false, OnClose::Ask, asked(5, false)),
            CloseStep::StopAndQuitUnanswered
        );
        // Shown: however long the owner thinks about it, it stays a question.
        assert_eq!(
            on_close_request(true, false, OnClose::Ask, asked(600, true)),
            CloseStep::Ask
        );
    }
}
