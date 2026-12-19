//! A suggested Windows taskbar overlay badge, as data. The app draws it
//! (for example with `WebviewWindow::set_overlay_icon`); this crate only
//! decides what it should say.

use serde::{Deserialize, Serialize};

/// What the taskbar overlay should show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BadgeSuggestion {
    /// Items waiting on the owner. A capped source means "at least".
    pub count: u64,
    /// Overlay text: `None` clears the overlay; otherwise "1" to "9", "9+",
    /// or "!" while a critical item is active.
    pub overlay: Option<String>,
    /// Accessible description for the overlay (Windows reads it out).
    pub description: String,
    pub critical: bool,
}

/// Build the suggestion from the digest's waiting-on-you total
/// (`aai_digest::Badges`), whether that total was capped, and whether a
/// critical condition (emergency stop, every account failing) is active.
pub fn badge_suggestion(waiting: u64, capped: bool, critical: bool) -> BadgeSuggestion {
    let overlay = if critical {
        Some("!".to_string())
    } else {
        match waiting {
            0 => None,
            1..=9 if !(capped && waiting == 9) => Some(waiting.to_string()),
            _ => Some("9+".to_string()),
        }
    };
    let at_least = if capped { "at least " } else { "" };
    let description = match (critical, waiting) {
        (true, 0) => "Critical: AmericanAI needs you now".to_string(),
        (true, n) => format!("Critical: AmericanAI needs you now; {at_least}{n} waiting"),
        (false, 0) => "Nothing waiting on you".to_string(),
        (false, 1) if !capped => "1 item waiting on you".to_string(),
        (false, n) => format!("{at_least}{n} items waiting on you"),
    };
    BadgeSuggestion {
        count: waiting,
        overlay,
        description,
        critical,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_text() {
        assert_eq!(badge_suggestion(0, false, false).overlay, None);
        assert_eq!(
            badge_suggestion(1, false, false).overlay.as_deref(),
            Some("1")
        );
        assert_eq!(
            badge_suggestion(9, false, false).overlay.as_deref(),
            Some("9")
        );
        assert_eq!(
            badge_suggestion(9, true, false).overlay.as_deref(),
            Some("9+")
        );
        assert_eq!(
            badge_suggestion(10, false, false).overlay.as_deref(),
            Some("9+")
        );
        assert_eq!(
            badge_suggestion(0, false, true).overlay.as_deref(),
            Some("!")
        );
    }

    #[test]
    fn description() {
        assert_eq!(
            badge_suggestion(1, false, false).description,
            "1 item waiting on you"
        );
        assert_eq!(
            badge_suggestion(1000, true, false).description,
            "at least 1000 items waiting on you"
        );
        assert!(
            badge_suggestion(2, false, true)
                .description
                .starts_with("Critical")
        );
    }
}
