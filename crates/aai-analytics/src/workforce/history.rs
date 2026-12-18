//! What a task's recorded status changes say about review, rework and blocking.

use crate::range::{TimeRange, seconds_between};
use chrono::{DateTime, Utc};

/// One row of `task_status_history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    /// `None` for the row written at creation.
    pub from: Option<String>,
    pub to: String,
    pub at: DateTime<Utc>,
}

/// Facts folded from one task's history (ordered by `seq`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskHistoryFacts {
    /// The history starts with the creation row, i.e. it is complete.
    pub complete: bool,
    /// Times the task entered `reviewing` or `testing`, ever.
    pub review_entries: u64,
    /// Times the task was sent back: `reviewing|testing -> in_progress`, ever.
    pub reworks_ever: u64,
    pub reworks_in_range: u64,
    /// Transitions to `failed` inside the range.
    pub failures_in_range: u64,
    /// Transitions to `blocked` inside the range.
    pub blocks_in_range: u64,
    /// Seconds spent in `blocked` inside the range (open blocks run to
    /// `min(range.end, now)`).
    pub blocked_seconds: f64,
    /// When the task last changed status (any time before the range end).
    pub last_change: Option<DateTime<Utc>>,
}

fn is_review(status: &str) -> bool {
    matches!(status, "reviewing" | "testing")
}

pub fn fold_history(
    rows: &[Transition],
    range: &TimeRange,
    now: DateTime<Utc>,
) -> TaskHistoryFacts {
    let observed_end = range.end.min(now);
    let mut f = TaskHistoryFacts {
        complete: rows.first().is_some_and(|r| r.from.is_none()),
        last_change: rows.last().map(|r| r.at),
        ..TaskHistoryFacts::default()
    };
    for (i, r) in rows.iter().enumerate() {
        let in_range = range.contains(r.at);
        if is_review(&r.to) {
            f.review_entries += 1;
        }
        if r.to == "in_progress" && r.from.as_deref().is_some_and(is_review) {
            f.reworks_ever += 1;
            if in_range {
                f.reworks_in_range += 1;
            }
        }
        if r.to == "failed" && in_range {
            f.failures_in_range += 1;
        }
        if r.to == "blocked" {
            if in_range {
                f.blocks_in_range += 1;
            }
            let end = rows.get(i + 1).map_or(observed_end, |n| n.at);
            let from = r.at.max(range.start);
            let to = end.min(observed_end);
            if to > from {
                f.blocked_seconds += seconds_between(from, to);
            }
        }
    }
    f
}

impl TaskHistoryFacts {
    /// Went through review at least once and was never sent back.
    pub fn accepted_first_time(&self) -> Option<bool> {
        (self.review_entries > 0).then_some(self.reworks_ever == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::UtcOffset;
    use chrono::Duration;

    fn t(h: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000) + Duration::hours(h)
    }

    fn tr(from: Option<&str>, to: &str, h: i64) -> Transition {
        Transition {
            from: from.map(str::to_string),
            to: to.into(),
            at: t(h),
        }
    }

    fn range() -> TimeRange {
        TimeRange::new(t(0), t(24), UtcOffset::UTC).unwrap()
    }

    #[test]
    fn first_time_acceptance_and_rework() {
        let clean = [
            tr(None, "ready", -3),
            tr(Some("ready"), "in_progress", 1),
            tr(Some("in_progress"), "reviewing", 2),
            tr(Some("reviewing"), "completed", 3),
        ];
        let f = fold_history(&clean, &range(), t(100));
        assert!(f.complete);
        assert_eq!(f.accepted_first_time(), Some(true));
        assert_eq!(f.reworks_ever, 0);

        let reworked = [
            tr(Some("ready"), "in_progress", -30),
            tr(Some("in_progress"), "reviewing", -20),
            tr(Some("reviewing"), "in_progress", -10), // rework before the range
            tr(Some("in_progress"), "testing", 1),
            tr(Some("testing"), "in_progress", 2), // rework in the range
            tr(Some("in_progress"), "reviewing", 3),
            tr(Some("reviewing"), "completed", 4),
        ];
        let f = fold_history(&reworked, &range(), t(100));
        assert!(!f.complete);
        assert_eq!(f.accepted_first_time(), Some(false));
        assert_eq!((f.reworks_ever, f.reworks_in_range), (2, 1));

        let unreviewed = [
            tr(None, "in_progress", 1),
            tr(Some("in_progress"), "completed", 2),
        ];
        assert_eq!(
            fold_history(&unreviewed, &range(), t(100)).accepted_first_time(),
            None
        );
    }

    #[test]
    fn blocked_time_is_clipped_and_open_blocks_run_to_now() {
        let rows = [
            tr(None, "ready", -10),
            tr(Some("ready"), "blocked", -2), // 2h before the range + 3h inside
            tr(Some("blocked"), "ready", 3),
            tr(Some("ready"), "failed", 4),
            tr(Some("failed"), "ready", 5),
            tr(Some("ready"), "blocked", 6), // open, now = 10h
        ];
        let f = fold_history(&rows, &range(), t(10));
        assert_eq!(f.blocked_seconds, (3.0 + 4.0) * 3600.0);
        assert_eq!(f.blocks_in_range, 1);
        assert_eq!(f.failures_in_range, 1);
        assert_eq!(f.last_change, Some(t(6)));
    }

    #[test]
    fn empty_history_is_incomplete_and_silent() {
        let f = fold_history(&[], &range(), t(10));
        assert!(!f.complete);
        assert_eq!(f.accepted_first_time(), None);
        assert_eq!(f.blocked_seconds, 0.0);
    }
}
