use super::*;
use crate::ids::WorkflowRunId;
use crate::model::{ApprovalDecisionRecord, ApprovalState, StepStatus};

#[test]
fn limits_must_be_positive_and_bounded() {
    assert_eq!(limit_micros(5.0), Some(5_000_000));
    assert_eq!(limit_micros(0.25), Some(250_000));
    assert_eq!(limit_micros(0.0), None);
    assert_eq!(limit_micros(-1.0), None);
    assert_eq!(limit_micros(f64::NAN), None);
    assert_eq!(limit_micros(MAX_LIMIT_USD + 1.0), None);
}

#[test]
fn an_estimate_within_the_limit_does_not_hold() {
    assert_eq!(hold_prompt("Daily news", 5.0, &Ok(Some(4.99))), None);
    assert_eq!(hold_prompt("Daily news", 5.0, &Ok(Some(5.0))), None);
}

#[test]
fn an_estimate_above_the_limit_holds_with_both_amounts() {
    let p = hold_prompt("Daily news", 5.0, &Ok(Some(7.5))).unwrap();
    assert!(p.contains("$7.50"), "{p}");
    assert!(p.contains("$5.00"), "{p}");
    assert!(p.contains("waits for you"), "{p}");
}

#[test]
fn no_estimate_or_a_failed_one_holds_and_never_passes() {
    let p = hold_prompt("Daily news", 5.0, &Ok(None)).unwrap();
    assert!(p.contains("no cost estimate yet"), "{p}");
    let p = hold_prompt("Daily news", 5.0, &Err("database busy".into())).unwrap();
    assert!(p.contains("database busy"), "{p}");
}

fn step(source: ApprovalSource, approved: Option<bool>) -> StepRun {
    StepRun {
        run_id: WorkflowRunId::new(),
        step_id: "s".into(),
        seq: 1,
        status: StepStatus::Succeeded,
        attempts: 1,
        interruptions: 0,
        input: None,
        output: None,
        error: None,
        approval: Some(ApprovalState {
            source,
            reference: None,
            prompt: String::new(),
            requested_at: Utc::now(),
            reminders: 0,
            decision: approved.map(|approved| ApprovalDecisionRecord {
                approved,
                by: "owner".into(),
                note: None,
                at: Utc::now(),
            }),
        }),
        wake_at: None,
        started_at: Utc::now(),
        finished_at: None,
    }
}

#[test]
fn only_an_approved_cost_check_counts_for_the_run() {
    assert!(!cost_already_approved(&[]));
    assert!(!cost_already_approved(&[step(ApprovalSource::Cost, None)]));
    assert!(!cost_already_approved(&[step(
        ApprovalSource::Cost,
        Some(false)
    )]));
    assert!(!cost_already_approved(&[step(
        ApprovalSource::Risk,
        Some(true)
    )]));
    assert!(cost_already_approved(&[
        step(ApprovalSource::Risk, Some(true)),
        step(ApprovalSource::Cost, Some(true)),
    ]));
}
