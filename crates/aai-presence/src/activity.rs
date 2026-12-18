//! The pure `PresenceState` -> `Activity` builder.
//!
//! Every string the builder emits is either a fixed phrase from this file or
//! a sanitised company / repository name (detailed level only). Tests in
//! `tests/builder.rs` check that for every combination of settings and state.

use crate::settings::{DetailLevel, PresenceSettings};
use crate::state::{PresenceState, sanitize_company_name, sanitize_repository_name};
use serde::{Deserialize, Serialize};

/// Discord's limit for `details`, `state` and the hover texts.
pub const MAX_TEXT_CHARS: usize = 128;
/// Art asset key of the large image (upload in the Developer Portal).
pub const LARGE_IMAGE_KEY: &str = "americanai_logo";
pub const LARGE_TEXT: &str = "AmericanAI";
/// Art asset key of the small "working" badge.
pub const SMALL_WORKING_KEY: &str = "working";
/// Art asset key of the small "idle" badge.
pub const SMALL_IDLE_KEY: &str = "idle";
pub const BUTTON_LABEL: &str = "Try AmericanAI";
pub const BUTTON_URL: &str = "https://github.com/Dom-in/AmericanAI";

/// The activity sent with `SET_ACTIVITY`, in Discord's field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    /// 0 = "Playing", the only type that shows as "Playing AmericanAI".
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<ActivityTimestamps>,
    pub assets: ActivityAssets,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<ActivityButton>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityTimestamps {
    /// Unix seconds; Discord shows the time elapsed since.
    pub start: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityAssets {
    pub large_image: String,
    pub large_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityButton {
    pub label: String,
    pub url: String,
}

/// Cut `text` so it is at most `max` UTF-16 code units long (how Discord
/// counts), on a character boundary, ending with "…" when shortened.
pub fn truncate_chars(text: &str, max: usize) -> String {
    let units: usize = text.chars().map(char::len_utf16).sum();
    if units <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        // Leave one unit for the ellipsis.
        if used + c.len_utf16() > max.saturating_sub(1) {
            break;
        }
        used += c.len_utf16();
        out.push(c);
    }
    let mut out = out.trim_end().to_owned();
    if max > 0 {
        out.push('…');
    }
    out
}

/// Discord rejects `details` / `state` shorter than 2 characters.
fn text(s: impl Into<String>) -> Option<String> {
    let s = truncate_chars(&s.into(), MAX_TEXT_CHARS);
    (s.chars().count() >= 2).then_some(s)
}

fn employees_working(n: u32) -> String {
    if n == 1 {
        "1 employee working".to_owned()
    } else {
        format!("{n} employees working")
    }
}

/// The presence for this state, or `None` when it is turned off (the service
/// then clears it on Discord).
pub fn build_activity(state: &PresenceState, settings: &PresenceSettings) -> Option<Activity> {
    if !settings.enabled {
        return None;
    }
    let detailed = settings.detail == DetailLevel::Detailed;
    let company = state
        .company
        .as_deref()
        .and_then(sanitize_company_name)
        .filter(|_| detailed && !state.locked);
    let repository = state
        .repository
        .as_deref()
        .and_then(sanitize_repository_name)
        .filter(|_| detailed && !state.locked);

    let running = match &company {
        Some(name) => format!("Running {name}"),
        None => "Running an AI company".to_owned(),
    };

    let (details, line, small): (String, Option<String>, Option<(&str, String)>) = if state.locked {
        // Nothing about the work while the app is locked.
        ("Using AmericanAI".to_owned(), None, None)
    } else if state.stopped {
        (
            running,
            Some("Work paused".to_owned()),
            Some((SMALL_IDLE_KEY, "Paused".to_owned())),
        )
    } else if state.working_employees > 0 {
        let count = employees_working(state.working_employees);
        let line = match (detailed, state.focus, &repository) {
            (true, Some(focus), Some(repo)) => format!("{} on {repo}", focus.phrase()),
            (true, Some(focus), None) => focus.phrase().to_owned(),
            _ => count.clone(),
        };
        (running, Some(line), Some((SMALL_WORKING_KEY, count)))
    } else if state.company.is_some() {
        (
            running,
            Some("Idle".to_owned()),
            Some((SMALL_IDLE_KEY, "Idle".to_owned())),
        )
    } else {
        ("Using AmericanAI".to_owned(), None, None)
    };

    let (small_image, small_text) = match small {
        Some((key, hover)) => (Some(key.to_owned()), text(hover)),
        None => (None, None),
    };

    Some(Activity {
        kind: 0,
        details: text(details),
        state: line.and_then(text),
        timestamps: state
            .session_started
            .filter(|_| settings.show_elapsed_time)
            .filter(|start| *start > 0)
            .map(|start| ActivityTimestamps { start }),
        assets: ActivityAssets {
            large_image: LARGE_IMAGE_KEY.to_owned(),
            large_text: LARGE_TEXT.to_owned(),
            small_image,
            small_text,
        },
        buttons: if settings.show_button {
            vec![ActivityButton {
                label: BUTTON_LABEL.to_owned(),
                url: BUTTON_URL.to_owned(),
            }]
        } else {
            Vec::new()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_counts_utf16_and_keeps_char_boundaries() {
        assert_eq!(truncate_chars("short", 128), "short");
        let long = "é".repeat(200);
        let cut = truncate_chars(&long, 128);
        assert_eq!(cut.encode_utf16().count(), 128);
        assert!(cut.ends_with('…'));
        // A 2-unit emoji is never split.
        let emoji = "😀".repeat(100);
        let cut = truncate_chars(&emoji, 128);
        assert!(cut.encode_utf16().count() <= 128);
        assert!(cut.chars().all(|c| c == '😀' || c == '…'));
    }
}
