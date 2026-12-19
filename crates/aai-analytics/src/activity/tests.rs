use super::*;
use chrono::Duration;

fn t(h: i64) -> DateTime<Utc> {
    DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000) + Duration::hours(h)
}

fn c(h: i64, status: &str) -> HealthChange {
    HealthChange {
        at: t(h),
        status: status.into(),
        error_kind: Some("rate_limited".into()),
        unavailable_until: None,
    }
}

#[test]
fn episodes_run_from_first_failure_to_next_healthy() {
    let history = [
        c(0, "healthy"),
        c(1, "degraded"),
        c(2, "unavailable"),
        c(3, "degraded"),
        c(5, "healthy"),
        c(6, "healthy"),
        c(8, "unavailable"),
    ];
    let eps = failure_episodes("a", &history);
    assert_eq!(eps.len(), 2);
    assert_eq!((eps[0].started_at, eps[0].recovered_at), (t(1), Some(t(5))));
    assert_eq!(eps[0].worst_status, "unavailable");
    assert_eq!((eps[1].started_at, eps[1].recovered_at), (t(8), None));
    assert!(failure_episodes("a", &[]).is_empty());
}

#[test]
fn handover_outcome_rules() {
    use HandoverOutcome::*;
    assert_eq!(
        handover_outcome(t(1), None, "completed", Some(t(3))),
        ContinuedToCompletion
    );
    assert_eq!(
        handover_outcome(t(1), None, "failed", Some(t(3))),
        RunFailed
    );
    assert_eq!(
        handover_outcome(t(1), Some(t(2)), "completed", Some(t(3))),
        HandedOverAgain
    );
    assert_eq!(handover_outcome(t(1), None, "working", None), StillOpen);
    assert_eq!(handover_outcome(t(1), None, "paused", None), StillOpen);
}
