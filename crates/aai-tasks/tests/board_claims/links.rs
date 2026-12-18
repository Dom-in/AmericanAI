//! Links and completion reports.

use super::*;

#[tokio::test]
async fn links_and_completion_reports_are_stored_with_the_task() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, who).await;
    fx.drain();
    let worker = fx.svc.acting_as(Actor::Employee(who));

    let pr = worker
        .add_link(
            t.id,
            NewLink::new(LinkKind::PullRequest, " https://example.test/pr/12 ").titled("Fix login"),
        )
        .await
        .unwrap();
    assert_eq!(pr.reference, "https://example.test/pr/12");
    assert_eq!(pr.added_by, Actor::Employee(who));
    let commit = worker
        .add_link(t.id, NewLink::new(LinkKind::Commit, "9f2c1ab"))
        .await
        .unwrap();
    worker
        .add_link(t.id, NewLink::new(LinkKind::File, "src/auth/login.rs"))
        .await
        .unwrap();
    worker
        .add_link(t.id, NewLink::new(LinkKind::Run, "run-42"))
        .await
        .unwrap();
    // The same reference twice is one link.
    let again = fx
        .svc
        .add_link(t.id, NewLink::new(LinkKind::Commit, "9f2c1ab"))
        .await
        .unwrap();
    assert_eq!(again, commit);
    let links = fx.svc.list_links(t.id).await.unwrap();
    let kinds: Vec<LinkKind> = links.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        vec![
            LinkKind::PullRequest,
            LinkKind::Commit,
            LinkKind::File,
            LinkKind::Run
        ]
    );
    assert_eq!(fx.svc.task_detail(t.id).await.unwrap().links, links);
    let events = fx.drain_kind(EventKind::TaskUpdated);
    assert_eq!(events.len(), 4);
    assert_eq!(events[0].payload["change"], "link_added");
    assert_eq!(events[0].payload["kind"], "pull_request");

    fx.svc.remove_link(commit.id).await.unwrap();
    assert_eq!(fx.svc.list_links(t.id).await.unwrap().len(), 3);
    assert!(matches!(
        fx.svc.remove_link(commit.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
    assert!(matches!(
        fx.svc
            .add_link(t.id, NewLink::new(LinkKind::Url, "   "))
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));

    // The report is stored with the result; it is not evidence.
    let report = CompletionReport {
        summary: " Login no longer loops ".into(),
        what_changed: vec!["session cookie is set before redirect".into(), "  ".into()],
        how_verified: vec!["integration test login_roundtrip".into()],
        follow_ups: vec!["rate-limit the endpoint".into()],
    };
    let stored = worker.record_completion_report(t.id, report).await.unwrap();
    let saved = stored.result.clone().unwrap().completion_report.unwrap();
    assert_eq!(saved.summary, "Login no longer loops");
    assert_eq!(saved.what_changed.len(), 1);
    assert_eq!(fx.svc.get_task(t.id).await.unwrap(), stored);
    let err = fx
        .svc
        .transition(t.id, aai_tasks::Transition::to(TaskStatus::Completed))
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::UnverifiedCriteria { .. }),
        "a report alone completes nothing"
    );
    // Supplying it with the evidence at completion keeps both.
    let mut result = passing(1);
    result.completion_report = Some(saved.clone());
    let done = fx.svc.complete(t.id, result).await.unwrap().task;
    assert_eq!(done.result.unwrap().completion_report, Some(saved));
    assert!(matches!(
        fx.svc
            .record_completion_report(t.id, CompletionReport::default())
            .await
            .unwrap_err(),
        TaskError::Conflict(_)
    ));
}
