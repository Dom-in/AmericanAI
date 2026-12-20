//! Focus mode: which items toast at once and which wait for a digest.
//!
//! - [`FocusMode::Off`]: every enabled kind toasts as it arrives (the
//!   per-kind rate limits and coalescing still apply). What preferences saved
//!   by v0.1.1 mean.
//! - [`FocusMode::DecisionsOnly`]: only urgent kinds ([`NotifyKind::is_urgent`])
//!   toast. Everything else raises no toast and stays in the app's own lists.
//! - [`FocusMode::Digest`]: urgent kinds toast at once; everything else is
//!   collected and released as one digest toast every
//!   [`crate::NotifyPrefs::digest_every_mins`]. The default when nothing was
//!   saved.
//!
//! Urgent kinds are never batched, in any mode.

use crate::format::{self, Candidate, Toast};
use crate::kind::NotifyKind;
use crate::policy::MAX_HELD_ITEMS;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Digest intervals the owner can choose, in minutes.
pub const DIGEST_INTERVALS: [u32; 3] = [15, 30, 60];

/// How notifications reach the owner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusMode {
    #[default]
    Off,
    DecisionsOnly,
    Digest,
}

/// Where one item goes under a focus mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// The normal path: toast now (or coalesced, rate limited, quiet hours).
    Immediate,
    /// Into the next digest.
    Digest,
    /// No toast; the item stays in the app's lists.
    Skip,
}

/// The routing rule. Pure: the same mode and kind always give the same route.
pub fn route(mode: FocusMode, kind: NotifyKind) -> Route {
    if mode == FocusMode::Off || kind.is_urgent() {
        return Route::Immediate;
    }
    match mode {
        FocusMode::Digest => Route::Digest,
        _ => Route::Skip,
    }
}

/// Items waiting for the next digest, counted per kind.
#[derive(Debug, Clone, Default)]
pub(crate) struct DigestBatch {
    items: BTreeMap<NotifyKind, Vec<Candidate>>,
    /// Items beyond [`MAX_HELD_ITEMS`] per kind, counted but not kept.
    overflow: BTreeMap<NotifyKind, u32>,
    /// When the first item of this batch arrived.
    opened: Option<DateTime<Utc>>,
}

impl DigestBatch {
    pub(crate) fn add(&mut self, c: Candidate, now: DateTime<Utc>) {
        self.opened.get_or_insert(now);
        let list = self.items.entry(c.kind).or_default();
        if list.len() < MAX_HELD_ITEMS {
            list.push(c);
        } else {
            *self.overflow.entry(c.kind).or_default() += 1;
        }
    }

    pub(crate) fn contains(&self, c: &Candidate) -> bool {
        self.items
            .get(&c.kind)
            .is_some_and(|l| l.iter().any(|h| h.subject_id == c.subject_id))
    }

    pub(crate) fn retract(&mut self, kind: NotifyKind, subject_id: &str) -> bool {
        let Some(list) = self.items.get_mut(&kind) else {
            return false;
        };
        let before = list.len();
        list.retain(|c| c.subject_id != subject_id);
        let removed = list.len() != before;
        if list.is_empty() && !self.overflow.contains_key(&kind) {
            self.items.remove(&kind);
        }
        if self.count() == 0 {
            self.clear();
        }
        removed
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn count(&self) -> u32 {
        self.parts()
            .iter()
            .map(|(_, n)| *n)
            .fold(0, u32::saturating_add)
    }

    pub(crate) fn count_of(&self, kind: NotifyKind) -> u32 {
        let kept = self.items.get(&kind).map_or(0, Vec::len);
        u32::try_from(kept)
            .unwrap_or(u32::MAX)
            .saturating_add(self.overflow.get(&kind).copied().unwrap_or(0))
    }

    /// When the batch is due: `every` after its first item.
    pub(crate) fn due(&self, every_mins: u32) -> Option<DateTime<Utc>> {
        self.opened
            .map(|t| t + Duration::minutes(i64::from(every_mins)))
    }

    /// `(kind, count)` for every kind in the batch, in `NotifyKind` order.
    pub(crate) fn parts(&self) -> Vec<(NotifyKind, u32)> {
        let mut kinds: Vec<NotifyKind> = self.items.keys().copied().collect();
        kinds.extend(self.overflow.keys().copied());
        kinds.sort();
        kinds.dedup();
        kinds
            .into_iter()
            .map(|k| (k, self.count_of(k)))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// Every kept item, for de-duplication once the digest went out.
    pub(crate) fn kept(&self) -> impl Iterator<Item = &Candidate> {
        self.items.values().flatten()
    }

    /// Drop kinds the owner no longer wants in the digest.
    pub(crate) fn retain_kinds(&mut self, keep: impl Fn(NotifyKind) -> bool) {
        self.items.retain(|k, _| keep(*k));
        self.overflow.retain(|k, _| keep(*k));
        if self.count() == 0 {
            self.clear();
        }
    }

    pub(crate) fn toast(&self) -> Option<Toast> {
        let parts = self.parts();
        (!parts.is_empty()).then(|| format::digest(&parts))
    }
}
