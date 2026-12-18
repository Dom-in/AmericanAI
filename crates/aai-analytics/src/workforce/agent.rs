//! Time spent in each agent status, reconstructed from recorded status changes.

use crate::range::{TimeRange, seconds_between};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};

/// One `agent_status_changed` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEvent {
    pub run_id: String,
    pub employee_id: String,
    pub at: DateTime<Utc>,
    /// snake_case `AgentStatus`.
    pub status: String,
}

/// When a run ended, if it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    pub finished_at: Option<DateTime<Utc>>,
}

fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "failed")
}

/// Seconds per status per employee inside `range`.
///
/// Rules (all from recorded data):
/// * a status lasts from its event to the run's next status event;
/// * the last status of a run lasts until the run's `finished_at`, or - for a
///   run that is still open - until `min(range.end, now)`;
/// * terminal statuses (`completed`, `failed`) have no duration;
/// * the time between a run's creation and its first status event is not
///   attributed: the initial status is not recorded;
/// * a run that no longer exists in `agent_runs` contributes only its closed
///   intervals.
///
/// `events` must be ordered by time.
pub fn status_seconds(
    events: &[StatusEvent],
    runs: &HashMap<String, RunEnd>,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> HashMap<String, BTreeMap<String, f64>> {
    let observed_end = range.end.min(now);
    let mut by_run: BTreeMap<&str, Vec<&StatusEvent>> = BTreeMap::new();
    for e in events {
        by_run.entry(e.run_id.as_str()).or_default().push(e);
    }
    let mut out: HashMap<String, BTreeMap<String, f64>> = HashMap::new();
    for (run_id, evs) in by_run {
        for (i, e) in evs.iter().enumerate() {
            if is_terminal(&e.status) {
                continue;
            }
            let end = match evs.get(i + 1) {
                Some(next) => next.at,
                None => match runs.get(run_id) {
                    Some(RunEnd {
                        finished_at: Some(f),
                    }) => *f,
                    Some(RunEnd { finished_at: None }) => observed_end,
                    None => e.at,
                },
            };
            let from = e.at.max(range.start);
            let to = end.min(observed_end);
            if to > from {
                *out.entry(e.employee_id.clone())
                    .or_default()
                    .entry(e.status.clone())
                    .or_default() += seconds_between(from, to);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::UtcOffset;
    use chrono::Duration;

    fn t(h: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000) + Duration::hours(h)
    }

    fn ev(run: &str, h: i64, status: &str) -> StatusEvent {
        StatusEvent {
            run_id: run.into(),
            employee_id: "e1".into(),
            at: t(h),
            status: status.into(),
        }
    }

    #[test]
    fn intervals_are_attributed_and_clipped() {
        let events = vec![
            ev("r1", -2, "working"), // 2h before the range, 1h inside
            ev("r1", 1, "blocked"),  // 1h..4h
            ev("r1", 4, "working"),  // 4h..5h
            ev("r1", 5, "completed"),
            ev("r2", 3, "waiting_for_resources"), // open: until now (10h)
            ev("gone", 2, "working"),             // run row missing: nothing
        ];
        let runs = HashMap::from([
            (
                "r1".to_string(),
                RunEnd {
                    finished_at: Some(t(5)),
                },
            ),
            ("r2".to_string(), RunEnd { finished_at: None }),
        ]);
        let range = TimeRange::new(t(0), t(24), UtcOffset::UTC).unwrap();
        let got = status_seconds(&events, &runs, &range, t(10));
        let e1 = &got["e1"];
        assert_eq!(e1["working"], 2.0 * 3600.0);
        assert_eq!(e1["blocked"], 3.0 * 3600.0);
        assert_eq!(e1["waiting_for_resources"], 7.0 * 3600.0);
        assert!(!e1.contains_key("completed"));
    }

    #[test]
    fn no_events_no_time() {
        let range = TimeRange::new(t(0), t(24), UtcOffset::UTC).unwrap();
        assert!(status_seconds(&[], &HashMap::new(), &range, t(10)).is_empty());
    }
}
