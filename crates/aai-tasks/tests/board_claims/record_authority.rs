//! Who may change a task's record.

use super::*;

fn not_authorised<T: std::fmt::Debug>(r: Result<T, TaskError>) -> bool {
    matches!(r, Err(TaskError::NotAuthorised(_)))
}

#[tokio::test]
async fn only_the_assignee_manager_owner_or_system_may_change_a_task() {
    let fx = Fx::new().await;
    let worker = fx.add_employee("Ada").await;
    let outsider = fx.add_employee("Eve").await;
    let manager = fx.add_employee("Max").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, worker).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(manager)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let eve = fx.svc.acting_as(Actor::Employee(outsider));

    assert!(not_authorised(
        eve.add_link(t.id, NewLink::new(LinkKind::Commit, "abc"))
            .await
    ));
    assert!(not_authorised(
        eve.set_progress_note(t.id, Some("all done".into())).await
    ));
    assert!(not_authorised(
        eve.record_result(
            t.id,
            TaskResult {
                summary: "hijacked".into(),
                ..Default::default()
            }
        )
        .await
    ));
    assert!(not_authorised(
        eve.record_completion_report(
            t.id,
            CompletionReport {
                summary: "mine".into(),
                ..Default::default()
            }
        )
        .await
    ));
    let link = fx
        .svc
        .acting_as(Actor::Employee(worker))
        .add_link(t.id, NewLink::new(LinkKind::Commit, "abc"))
        .await
        .unwrap();
    assert!(not_authorised(eve.remove_link(link.id).await));
    // Nothing the outsider tried was stored.
    let stored = fx.svc.get_task(t.id).await.unwrap();
    assert!(stored.result.is_none() && stored.progress_note.is_none());
    assert_eq!(fx.svc.list_links(t.id).await.unwrap().len(), 1);

    // The responsible manager, the owner and the system may.
    fx.svc
        .acting_as(Actor::Employee(manager))
        .set_progress_note(t.id, Some("on track".into()))
        .await
        .unwrap();
    fx.svc
        .acting_as(Actor::Owner)
        .add_link(t.id, NewLink::new(LinkKind::Url, "https://example.test"))
        .await
        .unwrap();
    fx.svc.remove_link(link.id).await.unwrap();
}

#[tokio::test]
async fn a_worker_cannot_verify_their_own_task_and_review_evidence_is_kept() {
    let fx = Fx::new().await;
    let worker = fx.add_employee("Ada").await;
    let manager = fx.add_employee("Max").await;
    let t = fx.task_with_criteria("t", &["tests pass", "docs"]).await;
    fx.start(t.id, worker).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(manager)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let ada = fx.svc.acting_as(Actor::Employee(worker));
    let max = fx.svc.acting_as(Actor::Employee(manager));

    // The worker cannot add evidence, by recording or by completing.
    assert!(not_authorised(ada.record_result(t.id, passing(2)).await));
    assert!(not_authorised(ada.complete(t.id, passing(2)).await));
    assert!(not_authorised(
        ada.record_result(
            t.id,
            TaskResult {
                test_results: Some(TestResults {
                    passed: 10,
                    ..Default::default()
                }),
                ..Default::default()
            }
        )
        .await
    ));
    assert!(fx.svc.get_task(t.id).await.unwrap().result.is_none());

    // The reviewer's evidence is stamped with their id.
    let reviewed = max
        .record_result(
            t.id,
            TaskResult {
                evidence: vec![evidence(Some(0), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let review = reviewed.result.unwrap().evidence;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].verified_by, Some(manager));

    // A later hand-in by the worker (or anyone) without that evidence keeps it.
    let handed_in = ada
        .record_result(
            t.id,
            TaskResult {
                summary: "implemented".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let result = handed_in.result.unwrap();
    assert_eq!(result.summary, "implemented");
    assert_eq!(result.evidence, review);
    let by_system = fx
        .svc
        .record_result(
            t.id,
            TaskResult {
                summary: "runtime summary".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_system.result.unwrap().evidence, review);
    // Resending what is stored is fine for the worker.
    ada.record_result(
        t.id,
        TaskResult {
            evidence: review.clone(),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The owner completes it with the remaining criterion; the reviewer's verdict stays.
    let done = fx
        .svc
        .acting_as(Actor::Owner)
        .record_result(
            t.id,
            TaskResult {
                evidence: vec![evidence(Some(1), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(done.result.as_ref().unwrap().evidence.len(), 2);
    assert!(
        fx.svc
            .transition(t.id, aai_tasks::Transition::to(TaskStatus::Completed))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_manager_who_is_also_the_assignee_is_only_a_worker() {
    let fx = Fx::new().await;
    let both = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, both).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(both)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(not_authorised(
        fx.svc
            .acting_as(Actor::Employee(both))
            .record_result(t.id, passing(1))
            .await
    ));
}
