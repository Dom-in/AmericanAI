//! Turning policy decisions into toast text.
//!
//! Titles are fixed strings chosen by kind. The only untrusted text that
//! can appear is the item's own title, sanitised and truncated by
//! [`sanitize_title`], and only for a single-item toast. Coalesced toasts
//! carry counts and fixed phrases only.

use crate::kind::NotifyKind;
use crate::link::{DeepLink, Screen};
use crate::sanitize::sanitize_title;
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
    }
}

/// Several kinds released together (typically when quiet hours end): one
/// toast, "5 items need you", linking to Home's attention list.
pub fn summary(parts: &[(NotifyKind, u32)]) -> Toast {
    let total: u32 = parts.iter().map(|(_, n)| *n).fold(0, u32::saturating_add);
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
    }
}
