//! Applying is idempotent and resumable.

use crate::common::*;
use aai_planner::{OwnerApproval, PlannerError, SessionStatus};
use std::collections::HashSet;

async fn approved(h: &Harness) -> aai_planner::PlanningSession {
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    h.service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap()
}

fn assert_no_duplicates(h: &Harness) {
    let titles = h.sink.task_titles();
    let unique: HashSet<&String> = titles.iter().collect();
    assert_eq!(titles.len(), unique.len(), "duplicate tasks: {titles:?}");
    assert_eq!(h.sink.counts(), (1, 2, 3));
}

#[tokio::test]
async fn a_session_applies_once() {
    let h = quiet_harness().await;
    let session = approved(&h).await;

    let first = h.service.apply(session.id).await.unwrap();
    let log = h.sink.log();
    let second = h.service.apply(session.id).await.unwrap();

    assert!(second.already_applied);
    assert_eq!(second.created_now, 0);
    assert_eq!(second.project, first.project);
    assert_eq!(second.tasks, first.tasks);
    assert_eq!(second.milestones, first.milestones);
    assert_eq!(h.sink.log(), log, "the second call did not touch the sink");
    assert_no_duplicates(&h);
}

#[tokio::test]
async fn a_crash_mid_apply_resumes_without_duplicating() {
    let h = quiet_harness().await;
    let session = approved(&h).await;

    // The sink fails while creating the second task.
    h.sink.state.lock().unwrap().fail_task_create = Some(2);
    let err = h.service.apply(session.id).await.unwrap_err();
    assert!(matches!(err, PlannerError::Sink(_)), "{err}");
    assert_eq!(h.sink.counts(), (1, 2, 1));
    assert!(
        !h.sink.log().iter().any(|l| l.starts_with("release_plan")),
        "nothing is released half-built"
    );
    assert_eq!(
        h.service.session(session.id).await.unwrap().status,
        SessionStatus::Approved
    );

    let report = h.service.apply(session.id).await.unwrap();
    assert!(!report.already_applied);
    assert_eq!(
        report.created_now, 2,
        "only the two missing tasks are created"
    );
    assert_eq!(
        report.reused, 4,
        "project, two milestones and the first task were found"
    );
    assert_eq!(report.tasks.len(), 3);
    assert_no_duplicates(&h);
    assert_eq!(
        h.sink.log().last().map(String::as_str),
        Some("release_plan 3")
    );
    assert_eq!(
        h.service.session(session.id).await.unwrap().status,
        SessionStatus::Applied
    );

    // Dependencies point at the task created before the crash.
    let (editor_id, _) = h.sink.task("Build the note editor");
    assert_eq!(
        h.sink.task("Implement note sync").1.dependencies,
        vec![editor_id]
    );
}

#[tokio::test]
async fn a_task_created_just_before_the_crash_is_adopted_not_recreated() {
    let h = quiet_harness().await;
    let session = approved(&h).await;

    // The sink creates the second task, then the acknowledgement is lost.
    h.sink.state.lock().unwrap().lose_task_ack = Some(2);
    assert!(h.service.apply(session.id).await.is_err());
    assert_eq!(h.sink.counts(), (1, 2, 2));

    let report = h.service.apply(session.id).await.unwrap();
    assert_eq!(
        report.created_now, 1,
        "only the third task was still missing"
    );
    assert_eq!(report.reused, 5);
    assert_no_duplicates(&h);
    let (sync_id, _) = h.sink.task("Implement note sync");
    assert_eq!(
        report.tasks["sync"], sync_id,
        "the adopted task is the one the sink already had"
    );
}

#[tokio::test]
async fn a_failed_release_is_retried_without_recreating_anything() {
    let h = quiet_harness().await;
    let session = approved(&h).await;

    h.sink.state.lock().unwrap().fail_step = Some("release_plan".into());
    assert!(h.service.apply(session.id).await.is_err());
    assert_eq!(h.sink.counts(), (1, 2, 3));
    assert_eq!(
        h.service.session(session.id).await.unwrap().status,
        SessionStatus::Approved
    );

    let report = h.service.apply(session.id).await.unwrap();
    assert_eq!(report.created_now, 0);
    assert_eq!(report.reused, 6);
    assert_no_duplicates(&h);
    assert_eq!(
        h.sink
            .log()
            .iter()
            .filter(|l| l.starts_with("release_plan"))
            .count(),
        1
    );
}

#[tokio::test]
async fn work_removed_behind_the_planners_back_is_reported() {
    let h = quiet_harness().await;
    let session = approved(&h).await;
    h.sink.state.lock().unwrap().fail_task_create = Some(2);
    assert!(h.service.apply(session.id).await.is_err());

    // Somebody deletes the task that had been created.
    {
        let mut state = h.sink.state.lock().unwrap();
        let (_, draft) = state.tasks.remove(0);
        state.by_origin.remove(&draft.origin.uri());
    }
    let err = h.service.apply(session.id).await.unwrap_err();
    assert!(matches!(err, PlannerError::ApplyInconsistent(_)), "{err}");
    assert!(err.to_string().contains("no longer exists"), "{err}");
    assert_eq!(h.sink.counts(), (1, 2, 0), "it is not silently recreated");
}

#[tokio::test]
async fn concurrent_applies_create_everything_once() {
    let h = quiet_harness().await;
    let session = approved(&h).await;
    let clone = h.service.clone();
    let (a, b) = tokio::join!(h.service.apply(session.id), clone.apply(session.id));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(
        a.already_applied != b.already_applied,
        "exactly one call did the work"
    );
    assert_no_duplicates(&h);
}

#[tokio::test]
async fn applying_needs_a_sink() {
    let h = quiet_harness().await;
    let session = approved(&h).await;
    let without = aai_planner::PlannerService::new(h.db.clone(), h.bus.clone(), Default::default());
    let err = without.apply(session.id).await.unwrap_err();
    assert!(
        matches!(err, PlannerError::NotConfigured("plan sink", _)),
        "{err}"
    );
}
