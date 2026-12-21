//! Turning policy decisions into toast text.
//!
//! Titles are fixed strings chosen by kind. The only untrusted text that
//! can appear is the item's own title, sanitised and truncated by
//! [`sanitize_title`], and only for a single-item toast. Coalesced toasts
//! carry counts and fixed phrases only.

use crate::kind::NotifyKind;
use crate::link::{DeepLink, Screen};
use crate::sanitize::sanitize_title;
use crate::sound::worth_a_sound;
use chrono::Duration;
use serde::{Deserialize, Serialize};

/// Something that may deserve a toast, as offered to the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: NotifyKind,
    /// The id of the thing it is about (approval, run, task, tool name...).
    /// Used for de-duplication and the deep link; dropped from the link if
    /// it is not a plain identifier.
    pub subject_id: String,
    /// Untrusted display text (a task title, a tool name). Sanitised before use.
    pub title: String,
}

impl Candidate {
    pub fn new(kind: NotifyKind, subject_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            kind,
            subject_id: subject_id.into(),
            title: title.into(),
        }
    }

    pub fn link(&self) -> DeepLink {
        DeepLink::for_item(self.kind, &self.subject_id)
    }
}

/// What a toast stands for, so a sink can treat a digest or a reminder
/// differently (one phone message per digest, for example).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastPurpose {
    /// One item, or several of one kind coalesced.
    #[default]
    Item,
    /// Several kinds released together (quiet hours ended).
    Summary,
    /// The focus-mode digest of batched items.
    Digest,
    /// A reminder about decisions that have waited a long time.
    Reminder,
    /// Sent by the owner from the settings, to see and hear one.
    Test,
}

/// A toast ready for a [`crate::NotificationSink`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Toast {
    /// `None` for a summary spanning several kinds.
    pub kind: Option<NotifyKind>,
    /// Short fixed text.
    pub title: String,
    /// One line: a sanitised item title, or counts and fixed phrases.
    pub body: String,
    /// Click-through target.
    pub link: DeepLink,
    /// How many items the toast stands for.
    pub count: u32,
    pub critical: bool,
    #[serde(default)]
    pub purpose: ToastPurpose,
    /// Make a sound. Set here when it needs the owner or tells of a failure;
    /// the host clears it when a sound is not wanted now ([`crate::SoundGate`]).
    #[serde(default)]
    pub sound: bool,
}

/// One item, one toast.
pub fn single(c: &Candidate) -> Toast {
    let title = sanitize_title(&c.title);
    Toast {
        kind: Some(c.kind),
        title: c.kind.label().to_string(),
        body: if title.is_empty() {
            c.kind.hint().to_string()
        } else {
            title
        },
        link: c.link(),
        count: 1,
        critical: c.kind.is_critical(),
        purpose: ToastPurpose::Item,
        sound: worth_a_sound(c.kind),
    }
}

/// Several items of one kind. With exactly one item left this is the same
/// as [`single`].
pub fn coalesced(kind: NotifyKind, count: u32, only: Option<&Candidate>) -> Toast {
    if count == 1
        && let Some(c) = only
    {
        return single(c);
    }
    Toast {
        kind: Some(kind),
        title: kind.count_phrase(count),
        body: kind.hint().to_string(),
        link: DeepLink::for_many(kind),
        count,
        critical: kind.is_critical(),
        purpose: ToastPurpose::Item,
        sound: worth_a_sound(kind),
    }
}

/// Several kinds released together (typically when quiet hours end): one
/// toast, "5 items need you", linking to Home's attention list.
pub fn summary(parts: &[(NotifyKind, u32)]) -> Toast {
    let total = total(parts);
    let body = parts
        .iter()
        .map(|(k, n)| k.count_phrase(*n))
        .collect::<Vec<_>>()
        .join(", ");
    Toast {
        kind: None,
        title: if total == 1 {
            "1 item needs you".to_string()
        } else {
            format!("{total} items need you")
        },
        body,
        link: DeepLink::screen(Screen::Home),
        count: total,
        critical: parts.iter().any(|(k, _)| k.is_critical()),
        purpose: ToastPurpose::Summary,
        sound: parts.iter().any(|(k, _)| worth_a_sound(*k)),
    }
}

/// The owner's own test, in the text the settings screen gives it.
pub fn test(title: &str, body: &str) -> Toast {
    Toast {
        kind: None,
        title: sanitize_title(title),
        body: sanitize_title(body),
        link: DeepLink::screen(Screen::Settings),
        count: 1,
        critical: false,
        purpose: ToastPurpose::Test,
        sound: true,
    }
}

fn total(parts: &[(NotifyKind, u32)]) -> u32 {
    parts.iter().map(|(_, n)| *n).fold(0, u32::saturating_add)
}

/// The focus-mode digest: one toast, "Digest: 5 updates", with the counts
/// per kind. Counts and fixed phrases only; no item text.
pub fn digest(parts: &[(NotifyKind, u32)]) -> Toast {
    let total = total(parts);
    let body = parts
        .iter()
        .map(|(k, n)| k.count_phrase(*n))
        .collect::<Vec<_>>()
        .join(", ");
    Toast {
        kind: None,
        title: if total == 1 {
            "Digest: 1 update".to_string()
        } else {
            format!("Digest: {total} updates")
        },
        body,
        link: DeepLink::screen(Screen::Home),
        count: total,
        critical: false,
        purpose: ToastPurpose::Digest,
        sound: parts.iter().any(|(k, _)| worth_a_sound(*k)),
    }
}

/// "5 h", "40 min", "2 d": how long something has waited.
pub fn waited(d: Duration) -> String {
    let mins = d.num_minutes().max(0);
    if mins < 60 {
        format!("{mins} min")
    } else if mins < 48 * 60 {
        format!("{} h", mins / 60)
    } else {
        format!("{} d", mins / (24 * 60))
    }
}

/// A reminder about decisions still waiting. `items` are the stale ones,
/// each with how long it has waited; `None` when there are none. The
/// wording says plainly that nothing goes ahead without the owner.
pub fn reminder(items: &[(Candidate, Duration)]) -> Option<Toast> {
    let (first, _) = items.first()?;
    let longest = items.iter().map(|(_, d)| *d).max()?;
    if items.len() == 1 {
        let title = sanitize_title(&first.title);
        let what = if title.is_empty() {
            first.kind.label().to_string()
        } else {
            title
        };
        return Some(Toast {
            kind: Some(first.kind),
            title: format!("Still waiting: {}", first.kind.label()),
            body: format!("{what} (waiting {})", waited(longest)),
            link: first.link(),
            count: 1,
            critical: false,
            purpose: ToastPurpose::Reminder,
            sound: true,
        });
    }
    let n = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let one_kind = items.iter().all(|(c, _)| c.kind == first.kind);
    Some(Toast {
        kind: one_kind.then_some(first.kind),
        title: format!("{n} decisions still waiting"),
        body: format!(
            "The oldest has waited {}. Nothing goes ahead until you decide.",
            waited(longest)
        ),
        link: if one_kind {
            DeepLink::for_many(first.kind)
        } else {
            DeepLink::screen(Screen::Home)
        },
        count: n,
        critical: false,
        purpose: ToastPurpose::Reminder,
        sound: true,
    })
}
