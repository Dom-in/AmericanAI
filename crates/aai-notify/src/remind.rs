//! Reminders about decisions that have waited a long time.
//!
//! A reminder is only a toast. Nothing here, and nothing a reminder leads
//! to, approves, denies or answers anything: a decision that is never made
//! simply keeps waiting, and keeps being reminded about.

use crate::format::Candidate;
use crate::kind::NotifyKind;
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeMap;

/// One item still waiting for the owner, and since when (from its record).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub candidate: Candidate,
    pub since: DateTime<Utc>,
}

impl Waiting {
    pub fn new(candidate: Candidate, since: DateTime<Utc>) -> Self {
        Self { candidate, since }
    }
}

/// When each waiting item was last reminded about.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reminders {
    last: BTreeMap<(NotifyKind, String), DateTime<Utc>>,
}

impl Reminders {
    pub(crate) fn clear(&mut self) {
        self.last.clear();
    }

    /// The owner was just told about this item (its own toast), so the
    /// first reminder is due a full interval later.
    pub(crate) fn note(&mut self, kind: NotifyKind, subject_id: String, now: DateTime<Utc>) {
        self.last.insert((kind, subject_id), now);
    }

    /// Whether the owner has been told about this item (toast or reminder).
    pub(crate) fn knows(&self, kind: NotifyKind, subject_id: &str) -> bool {
        self.last
            .keys()
            .any(|(k, id)| *k == kind && id == subject_id)
    }

    /// Forget items that no longer wait, so a new item with a reused id
    /// starts afresh.
    pub(crate) fn prune(&mut self, waiting: &[&Waiting]) {
        self.last.retain(|(k, id), _| {
            waiting
                .iter()
                .any(|w| w.candidate.kind == *k && w.candidate.subject_id == *id)
        });
    }

    /// Items due a reminder at `now`: waited at least `after`, and not
    /// reminded about within the last `after`. Each is recorded as reminded
    /// now. Returned with how long each has waited, longest first.
    pub(crate) fn take_due(
        &mut self,
        waiting: &[&Waiting],
        now: DateTime<Utc>,
        after: Duration,
    ) -> Vec<(Candidate, Duration)> {
        let mut due: Vec<(Candidate, Duration)> = waiting
            .iter()
            .filter(|w| now - w.since >= after)
            .filter(|w| {
                self.last
                    .get(&(w.candidate.kind, w.candidate.subject_id.clone()))
                    .is_none_or(|t| now - *t >= after)
            })
            .map(|w| (w.candidate.clone(), now - w.since))
            .collect();
        for (c, _) in &due {
            self.last.insert((c.kind, c.subject_id.clone()), now);
        }
        due.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.subject_id.cmp(&b.0.subject_id))
        });
        due
    }
}
