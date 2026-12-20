//! The notification policy: decides, item by item, whether to toast now,
//! hold for later (quiet hours, coalescing, rate limits) or drop.
//!
//! The policy is plain state with no clock and no I/O. The app calls
//! [`NotifyPolicy::offer`] for each new item and [`NotifyPolicy::flush`] on
//! a timer (every 30 to 60 seconds, and when quiet hours end) to release
//! held items as coalesced toasts and the focus-mode digest, and
//! [`NotifyPolicy::remind`] with what still waits for the owner.

use crate::error::NotifyResult;
use crate::focus::{self, DigestBatch, FocusMode, Route};
use crate::format::{self, Candidate, Toast};
use crate::kind::NotifyKind;
use crate::link::{DeepLink, FocusState};
use crate::prefs::{Moment, NotifyPrefs};
use crate::remind::{Reminders, Waiting};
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
    /// Focus mode: batched into the digest due at `until` (later if quiet
    /// hours are on then).
    Digest {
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
    /// Focus mode "decisions only": not a decision, so no toast.
    FocusMode,
}

/// What the next digest holds, for the settings screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DigestStatus {
    pub mode: FocusMode,
    pub every_mins: u32,
    /// Items waiting for the digest.
    pub pending: u32,
    /// Counts per kind.
    pub parts: Vec<(NotifyKind, u32)>,
    /// When the digest goes out, quiet hours aside. `None` when nothing waits.
    pub due: Option<DateTime<Utc>>,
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
    /// Focus mode: items waiting for the next digest.
    digest: DigestBatch,
    reminders: Reminders,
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
            digest: DigestBatch::default(),
            reminders: Reminders::default(),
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
        let (kind, id) = (c.kind, c.subject_id.clone());
        let decision = self.decide(c, now, focus);
        if kind.needs_decision() && !matches!(decision, Decision::Dropped(_)) {
            self.reminders.note(kind, id, now.utc);
        }
        decision
    }

    /// Whether the owner was already told about this decision, by its own
    /// toast or a reminder. A host that reminds before it offers new items
    /// skips these, so one item never raises two toasts at once.
    pub fn was_told(&self, kind: NotifyKind, subject_id: &str) -> bool {
        self.reminders.knows(kind, subject_id)
    }

    fn decide(&mut self, c: Candidate, now: Moment, focus: &FocusState) -> Decision {
        let kind = c.kind;
        if kind.is_chatty() {
            return Decision::Dropped(DropReason::Chatty);
        }
        if !self.prefs.enabled {
            return Decision::Dropped(DropReason::NotificationsOff);
        }
        let kp = self.prefs.for_kind(kind);
        let route = focus::route(self.prefs.focus, kind);
        match route {
            Route::Skip => return Decision::Dropped(DropReason::FocusMode),
            Route::Digest if !self.prefs.in_digest(kind) => {
                return Decision::Dropped(DropReason::KindOff);
            }
            Route::Immediate if !kp.toast => return Decision::Dropped(DropReason::KindOff),
            _ => {}
        }
        if self.prefs.suppress_when_focused && focus.is_showing(&c.link()) {
            return Decision::Dropped(DropReason::Focused);
        }
        if self.is_duplicate(&c, now.utc) {
            return Decision::Dropped(DropReason::Duplicate);
        }
        if route == Route::Digest {
            self.digest.add(c, now.utc);
            let until = self
                .digest
                .due(self.prefs.digest_every_mins)
                .unwrap_or(now.utc);
            return Decision::Held(HoldReason::Digest { until });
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
            self.digest.clear();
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
        if !quiet && let Some(t) = self.release_digest(now.utc, false) {
            toasts.push(t);
        }
        toasts
    }

    /// The digest, if it is due (or `force`, when the owner asks for it
    /// now). After a change of mode: back to off, what waited goes out at
    /// once; to decisions only, it is dropped (the items stay in the app).
    fn release_digest(&mut self, now: DateTime<Utc>, force: bool) -> Option<Toast> {
        let mode = self.prefs.focus;
        let prefs = &self.prefs;
        self.digest
            .retain_kinds(|k| prefs.in_digest(k) && focus::route(mode, k) != Route::Skip);
        let due = match mode {
            FocusMode::Digest => self.digest.due(self.prefs.digest_every_mins)?,
            _ => now,
        };
        if !force && due > now {
            return None;
        }
        let toast = self.digest.toast()?;
        let sent: Vec<(NotifyKind, String)> = self
            .digest
            .kept()
            .map(|c| (c.kind, c.subject_id.clone()))
            .collect();
        for (kind, id) in sent {
            self.recent.push_back((kind, id, now));
        }
        self.trim_recent(now);
        self.digest.clear();
        Some(toast)
    }

    /// Send the digest now, whatever its timer and quiet hours say: the
    /// owner asked for it. `None` when nothing waits.
    pub fn digest_now(&mut self, now: Moment) -> Option<Toast> {
        if !self.prefs.enabled {
            return None;
        }
        self.release_digest(now.utc, true)
    }

    /// What the next digest holds.
    pub fn digest_status(&self) -> DigestStatus {
        DigestStatus {
            mode: self.prefs.focus,
            every_mins: self.prefs.digest_every_mins,
            pending: self.digest.count(),
            parts: self.digest.parts(),
            due: self.digest.due(self.prefs.digest_every_mins),
        }
    }

    /// One reminder toast for decisions that have waited at least
    /// [`NotifyPrefs::remind_after_hours`], at most once per that many
    /// hours per item. `waiting` is everything still waiting now (items
    /// missing from it are forgotten). Quiet hours hold reminders back
    /// until they end.
    ///
    /// This only ever words a toast. It never approves, denies or answers.
    pub fn remind(
        &mut self,
        waiting: &[Waiting],
        now: Moment,
        focus: &FocusState,
    ) -> Option<Toast> {
        let Some(hours) = self.prefs.remind_after_hours.filter(|_| self.prefs.enabled) else {
            self.reminders.clear();
            return None;
        };
        let eligible: Vec<&Waiting> = waiting
            .iter()
            .filter(|w| {
                w.candidate.kind.needs_decision() && self.prefs.for_kind(w.candidate.kind).toast
            })
            .collect();
        self.reminders.prune(&eligible);
        if self.prefs.is_quiet(now.local) {
            return None;
        }
        let due = self
            .reminders
            .take_due(&eligible, now.utc, Duration::hours(i64::from(hours)));
        let toast = format::reminder(&due)?;
        if self.prefs.suppress_when_focused && focus.is_showing(&toast.link) {
            return None;
        }
        Some(toast)
    }

    /// Forget a held item that no longer needs the owner (the approval was
    /// decided, the run was retried). Returns whether it was held.
    pub fn retract(&mut self, kind: NotifyKind, subject_id: &str) -> bool {
        let in_digest = self.digest.retract(kind, subject_id);
        let Some(b) = self.held.get_mut(&kind) else {
            return in_digest;
        };
        let before = b.items.len();
        b.items.retain(|c| c.subject_id != subject_id);
        let removed = b.items.len() != before;
        if b.count() == 0 {
            self.held.remove(&kind);
        }
        removed || in_digest
    }

    /// How many items of `kind` are held.
    pub fn held_count(&self, kind: NotifyKind) -> u32 {
        self.held.get(&kind).map_or(0, Bucket::count)
    }

    /// The earliest time a held item may be released, ignoring quiet hours
    /// (whose end depends on the wall clock): a hint for the app's timer.
    pub fn next_due(&self) -> Option<DateTime<Utc>> {
        let digest = match self.prefs.focus {
            FocusMode::Digest => self.digest.due(self.prefs.digest_every_mins),
            _ => None,
        };
        self.held.values().map(|b| b.not_before).chain(digest).min()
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
        self.trim_recent(now);
    }

    fn trim_recent(&mut self, now: DateTime<Utc>) {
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
            .is_some_and(|b| b.items.iter().any(|h| h.subject_id == c.subject_id))
            || self.digest.contains(c);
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
