//! The notification policy: decides, item by item, whether to toast now,
//! hold for later (quiet hours, coalescing, rate limits) or drop.
//!
//! The policy is plain state with no clock and no I/O. The app calls
//! [`NotifyPolicy::offer`] for each new item and [`NotifyPolicy::flush`] on
//! a timer (every 30 to 60 seconds, and when quiet hours end) to release
//! held items as coalesced toasts.

use crate::error::NotifyResult;
use crate::format::{self, Candidate, Toast};
use crate::kind::NotifyKind;
use crate::link::{DeepLink, FocusState};
use crate::prefs::{Moment, NotifyPrefs};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// Window the per-kind rate limit counts over.
pub const RATE_WINDOW_SECS: i64 = 3600;
/// An item already toasted is not toasted again within this window.
pub const DEDUPE_SECS: i64 = 1800;
/// Held items remembered individually per kind; beyond this only counted.
pub const MAX_HELD_ITEMS: usize = 200;
const MAX_RECENT: usize = 1024;

/// What happened to an offered item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome", content = "detail")]
pub enum Decision {
    /// Toast it now.
    Show(Toast),
    /// Kept, to be released by a later [`NotifyPolicy::flush`].
    Held(HoldReason),
    /// No toast. The item still shows in the app's own lists.
    Dropped(DropReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "reason")]
pub enum HoldReason {
    QuietHours,
    /// Another toast of this kind went out recently; this one joins a
    /// coalesced toast at `until`.
    Coalescing {
        until: DateTime<Utc>,
    },
    /// The kind's hourly limit is used up until `until`.
    RateLimited {
        until: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DropReason {
    /// Low-value event kind; never toasts.
    Chatty,
    /// The owner turned toasts off entirely.
    NotificationsOff,
    /// The owner turned toasts off for this kind.
    KindOff,
    /// The owner is looking at the screen the item is on.
    Focused,
    /// The same item is already held or was toasted recently.
    Duplicate,
}

#[derive(Debug, Clone)]
struct Bucket {
    items: Vec<Candidate>,
    /// Items beyond [`MAX_HELD_ITEMS`], counted but not kept.
    overflow: u32,
    not_before: DateTime<Utc>,
}

impl Bucket {
    fn count(&self) -> u32 {
        u32::try_from(self.items.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.overflow)
    }

    fn link(&self, kind: NotifyKind) -> DeepLink {
        match (self.count(), self.items.first()) {
            (1, Some(c)) => c.link(),
            _ => DeepLink::for_many(kind),
        }
    }

    fn toast(&self, kind: NotifyKind) -> Toast {
        format::coalesced(kind, self.count(), self.items.first())
    }
}

/// The policy state for one owner.
#[derive(Debug, Clone)]
pub struct NotifyPolicy {
    prefs: NotifyPrefs,
    /// When each kind last toasted, within the rate window.
    shown: BTreeMap<NotifyKind, VecDeque<DateTime<Utc>>>,
    held: BTreeMap<NotifyKind, Bucket>,
    /// Items toasted recently, for de-duplication.
    recent: VecDeque<(NotifyKind, String, DateTime<Utc>)>,
}

impl NotifyPolicy {
    /// A policy with validated preferences.
    pub fn new(prefs: NotifyPrefs) -> NotifyResult<Self> {
        prefs.validate()?;
        Ok(Self {
            prefs,
            shown: BTreeMap::new(),
            held: BTreeMap::new(),
            recent: VecDeque::new(),
        })
    }

    pub fn prefs(&self) -> &NotifyPrefs {
        &self.prefs
    }

    /// Replace the preferences. Held items are kept; [`Self::flush`]
    /// re-checks them against the new settings.
    pub fn set_prefs(&mut self, prefs: NotifyPrefs) -> NotifyResult<()> {
        prefs.validate()?;
        self.prefs = prefs;
        Ok(())
    }

    /// Decide what to do with a new item.
    pub fn offer(&mut self, c: Candidate, now: Moment, focus: &FocusState) -> Decision {
        let kind = c.kind;
        if kind.is_chatty() {
            return Decision::Dropped(DropReason::Chatty);
        }
        if !self.prefs.enabled {
            return Decision::Dropped(DropReason::NotificationsOff);
        }
        let kp = self.prefs.for_kind(kind);
        if !kp.toast {
            return Decision::Dropped(DropReason::KindOff);
        }
        if self.prefs.suppress_when_focused && focus.is_showing(&c.link()) {
            return Decision::Dropped(DropReason::Focused);
        }
        if self.is_duplicate(&c, now.utc) {
            return Decision::Dropped(DropReason::Duplicate);
        }
        let quiet = self.prefs.is_quiet(now.local);
        if kind.is_critical() {
            if quiet && !self.prefs.critical_bypasses_quiet_hours {
                self.hold(c, now.utc);
                return Decision::Held(HoldReason::QuietHours);
            }
            return Decision::Show(self.show_one(c, now.utc));
        }
        if quiet {
            self.hold(c, now.utc);
            return Decision::Held(HoldReason::QuietHours);
        }
        if let Some(b) = self.held.get(&kind) {
            let until = b.not_before.max(now.utc);
            self.hold(c, until);
            return Decision::Held(HoldReason::Coalescing { until });
        }
        if let Some(last) = self.shown.get(&kind).and_then(|q| q.back()) {
            let until = *last + Duration::seconds(i64::from(kp.coalesce_secs));
            if now.utc < until {
                self.hold(c, until);
                return Decision::Held(HoldReason::Coalescing { until });
            }
        }
        if let Some(until) = self.rate_blocked(kind, now.utc) {
            self.hold(c, until);
            return Decision::Held(HoldReason::RateLimited { until });
        }
        Decision::Show(self.show_one(c, now.utc))
    }

    /// Release held items that are due. Kinds released together are
    /// combined into one summary toast; critical kinds always toast alone.
    pub fn flush(&mut self, now: Moment, focus: &FocusState) -> Vec<Toast> {
        if !self.prefs.enabled {
            self.held.clear();
            return Vec::new();
        }
        let quiet = self.prefs.is_quiet(now.local);
        let bypass = self.prefs.critical_bypasses_quiet_hours;
        let mut critical = Vec::new();
        let mut ready: Vec<(NotifyKind, Bucket)> = Vec::new();
        let kinds: Vec<NotifyKind> = self.held.keys().copied().collect();
        for kind in kinds {
            if !self.prefs.for_kind(kind).toast {
                self.held.remove(&kind);
                continue;
            }
            let Some(b) = self.held.get(&kind) else {
                continue;
            };
            if b.count() == 0 {
                self.held.remove(&kind);
                continue;
            }
            if b.not_before > now.utc || (quiet && !(kind.is_critical() && bypass)) {
                continue;
            }
            if !kind.is_critical()
                && let Some(until) = self.rate_blocked(kind, now.utc)
            {
                if let Some(b) = self.held.get_mut(&kind) {
                    b.not_before = until;
                }
                continue;
            }
            let Some(b) = self.held.remove(&kind) else {
                continue;
            };
            if self.prefs.suppress_when_focused && focus.is_showing(&b.link(kind)) {
                continue;
            }
            if kind.is_critical() {
                critical.push((kind, b));
            } else {
                ready.push((kind, b));
            }
        }

        let mut toasts: Vec<Toast> = critical.iter().map(|(k, b)| b.toast(*k)).collect();
        match ready.len() {
            0 => {}
            1 => toasts.extend(ready.iter().map(|(k, b)| b.toast(*k))),
            _ => {
                let parts: Vec<(NotifyKind, u32)> =
                    ready.iter().map(|(k, b)| (*k, b.count())).collect();
                let summary = format::summary(&parts);
                if !(self.prefs.suppress_when_focused && focus.is_showing(&summary.link)) {
                    toasts.push(summary);
                }
            }
        }
        for (kind, b) in critical.iter().chain(ready.iter()) {
            self.record(*kind, &b.items, now.utc);
        }
        toasts
    }

    /// Forget a held item that no longer needs the owner (the approval was
    /// decided, the run was retried). Returns whether it was held.
    pub fn retract(&mut self, kind: NotifyKind, subject_id: &str) -> bool {
        let Some(b) = self.held.get_mut(&kind) else {
            return false;
        };
        let before = b.items.len();
        b.items.retain(|c| c.subject_id != subject_id);
        let removed = b.items.len() != before;
        if b.count() == 0 {
            self.held.remove(&kind);
        }
        removed
    }

    /// How many items of `kind` are held.
    pub fn held_count(&self, kind: NotifyKind) -> u32 {
        self.held.get(&kind).map_or(0, Bucket::count)
    }

    /// The earliest time a held item may be released, ignoring quiet hours
    /// (whose end depends on the wall clock): a hint for the app's timer.
    pub fn next_due(&self) -> Option<DateTime<Utc>> {
        self.held.values().map(|b| b.not_before).min()
    }

    fn show_one(&mut self, c: Candidate, now: DateTime<Utc>) -> Toast {
        let toast = format::single(&c);
        self.record(c.kind, std::slice::from_ref(&c), now);
        toast
    }

    fn hold(&mut self, c: Candidate, not_before: DateTime<Utc>) {
        let b = self.held.entry(c.kind).or_insert_with(|| Bucket {
            items: Vec::new(),
            overflow: 0,
            not_before,
        });
        b.not_before = b.not_before.max(not_before);
        if b.items.len() < MAX_HELD_ITEMS {
            b.items.push(c);
        } else {
            b.overflow = b.overflow.saturating_add(1);
        }
    }

    fn record(&mut self, kind: NotifyKind, items: &[Candidate], now: DateTime<Utc>) {
        let q = self.shown.entry(kind).or_default();
        q.push_back(now);
        let horizon = now - Duration::seconds(RATE_WINDOW_SECS);
        while q.front().is_some_and(|t| *t <= horizon) {
            q.pop_front();
        }
        for c in items {
            self.recent.push_back((kind, c.subject_id.clone(), now));
        }
        let dedupe_horizon = now - Duration::seconds(DEDUPE_SECS);
        while self
            .recent
            .front()
            .is_some_and(|(_, _, t)| *t <= dedupe_horizon)
            || self.recent.len() > MAX_RECENT
        {
            self.recent.pop_front();
        }
    }

    fn is_duplicate(&self, c: &Candidate, now: DateTime<Utc>) -> bool {
        let horizon = now - Duration::seconds(DEDUPE_SECS);
        let held = self
            .held
            .get(&c.kind)
            .is_some_and(|b| b.items.iter().any(|h| h.subject_id == c.subject_id));
        held || self
            .recent
            .iter()
            .any(|(k, id, t)| *k == c.kind && *id == c.subject_id && *t > horizon)
    }

    /// `Some(until)` when the kind used its hourly allowance.
    fn rate_blocked(&self, kind: NotifyKind, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let max = usize::try_from(self.prefs.for_kind(kind).max_per_hour).unwrap_or(usize::MAX);
        let horizon = now - Duration::seconds(RATE_WINDOW_SECS);
        let q = self.shown.get(&kind)?;
        let live = q.iter().filter(|t| **t > horizon);
        let oldest = *live.clone().next()?;
        (live.count() >= max).then(|| oldest + Duration::seconds(RATE_WINDOW_SECS))
    }
}
