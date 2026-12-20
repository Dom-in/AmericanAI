//! "Ask me when one run would exceed $X": scheduled runs whose estimate is
//! above the owner's limit, or unknown, wait for an approval and are never
//! approved by the engine.

use super::*;

fn scheduled_two_steps() -> WorkflowSpec {
    let mut spec = manual(
        "Nightly research",
        vec![
            echo("first", json!({})).then("second"),
            echo("second", json!({})),
        ],
    );
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::daily_at("12:00"),
    };
    spec
}

/// Fire the 12:00 occurrence and return the run.
async fn fire(f: &Fx) -> WorkflowRunId {
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    let report = f.tick().await;
    assert_eq!(report.fired.len(), 1, "{report:?}");
    report.fired[0].1
}

#[tokio::test]
async fn without_a_limit_nothing_is_held() {
    let f = Fx::new().await;
    f.cost.set(Ok(Some(1_000.0)));
    f.create(scheduled_two_steps()).await;
    let run = fire(&f).await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
}

#[tokio::test]
async fn an_estimate_within_the_limit_runs() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    assert_eq!(
        f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap(),
        Some(5.0)
    );
    f.cost.set(Ok(Some(4.0)));
    let run = fire(&f).await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
}

#[tokio::test]
async fn an_estimate_above_the_limit_waits_for_the_owner_once_per_run() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap();
    f.cost.set(Ok(Some(7.5)));
    let run = fire(&f).await;

    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert_eq!(f.exec.count(), 0, "nothing ran before the decision");
    let pending = f.svc.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].approval.source, ApprovalSource::Cost);
    assert!(pending[0].approval.prompt.contains("$7.50"));

    // Time passing never approves it.
    f.advance(Duration::days(2));
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);

    f.svc.approve(run, "owner", None).await.unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(
        f.exec.order(),
        ["first", "second"],
        "the second model step is covered by the same approval"
    );
}

#[tokio::test]
async fn no_estimate_waits_and_a_rejection_cancels_the_run() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap();
    f.cost.set(Ok(None));
    let run = fire(&f).await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert!(
        f.step(run, "first")
            .await
            .approval
            .unwrap()
            .prompt
            .contains("no cost estimate yet")
    );
    f.svc.reject(run, "owner", None).await.unwrap();
    assert_eq!(f.status(run).await, RunStatus::Cancelled);
    assert_eq!(f.exec.count(), 0);
}

#[tokio::test]
async fn a_failed_estimate_waits_too() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap();
    f.cost.set(Err("database busy".into()));
    let run = fire(&f).await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
}

#[tokio::test]
async fn run_now_by_a_person_is_not_held() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap();
    f.cost.set(Ok(Some(50.0)));
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
}

#[tokio::test]
async fn limits_are_validated_and_can_be_removed() {
    let f = Fx::new().await;
    let wf = f.create(scheduled_two_steps()).await;
    assert!(f.svc.set_cost_limit(wf.id, Some(0.0)).await.is_err());
    assert!(f.svc.set_cost_limit(wf.id, Some(-2.0)).await.is_err());
    assert_eq!(f.svc.cost_limit(wf.id).await.unwrap(), None);
    f.svc.set_cost_limit(wf.id, Some(2.5)).await.unwrap();
    assert_eq!(f.svc.cost_limit(wf.id).await.unwrap(), Some(2.5));
    assert_eq!(f.svc.set_cost_limit(wf.id, None).await.unwrap(), None);
}
