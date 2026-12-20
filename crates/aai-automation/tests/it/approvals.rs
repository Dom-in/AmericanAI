//! Approval gates: pause, approve, reject, timeout, and surviving a restart.

use super::*;

fn gated(on_reject: Option<&str>, timeout_secs: Option<u64>) -> WorkflowSpec {
    manual(
        "Release",
        vec![
            echo("prepare", json!({})).then("gate"),
            Step::new(
                "gate",
                StepKind::Approval {
                    prompt: "Publish {{ steps.prepare.output.step }} for {{ payload.project }}?"
                        .into(),
                    timeout_secs,
                    if_unanswered: IfUnanswered::Deny,
                    on_reject: on_reject.map(str::to_string),
                },
            )
            .then("publish"),
            echo(
                "publish",
                json!({"approved_by": "{{ steps.gate.output.by }}"}),
            ),
            echo("apologise", json!({"why": "{{ steps.gate.output.note? }}"})),
        ],
    )
}

fn held_events(bus: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Event> {
    drain(bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowNeedsApproval)
        .collect()
}

#[tokio::test]
async fn an_action_held_for_its_risk_is_announced_too() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let wf = f
        .create(manual(
            "Risky",
            vec![Step::action("danger", "test.danger", json!({}))],
        ))
        .await;
    f.start(&wf, json!({})).await;
    f.tick().await;
    let asked = held_events(&mut bus);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].payload["source"], "risk");
    assert_eq!(f.exec.count(), 0, "held, not run");
}

#[tokio::test]
async fn a_gate_pauses_the_run_until_someone_approves() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let wf = f.create(gated(None, None)).await;
    let run = f.start(&wf, json!({"project": "Apollo"})).await;
    f.tick().await;

    let r = f.run(run).await;
    assert_eq!(
        (r.status, r.current_step.as_deref(), r.wake_at),
        (RunStatus::WaitingApproval, Some("gate"), None)
    );
    assert_eq!(f.exec.order(), ["prepare"]);
    let asked = held_events(&mut bus);
    assert_eq!(asked.len(), 1, "the hold is announced once");
    assert_eq!(asked[0].payload["workflow_run_id"], json!(run));
    assert_eq!(asked[0].payload["prompt"], "Publish prepare for Apollo?");
    assert_eq!(asked[0].payload["source"], "gate");
    let pending = f.svc.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].workflow_name, "Release");
    assert_eq!(pending[0].approval.source, ApprovalSource::Gate);
    assert_eq!(
        pending[0].approval.prompt, "Publish prepare for Apollo?",
        "the prompt is rendered"
    );

    // Time passing changes nothing: there is no timeout.
    f.advance(Duration::days(3));
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert!(held_events(&mut bus).is_empty(), "waiting is not news");

    let approved = f
        .svc
        .approve(run, "dominik", Some("ship it".into()))
        .await
        .unwrap();
    assert_eq!(
        (approved.status, approved.current_step.as_deref()),
        (RunStatus::Queued, Some("publish"))
    );
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["prepare", "publish"]);
    assert_eq!(
        f.exec.of("publish")[0].params,
        json!({"approved_by": "dominik"})
    );

    let gate = f.step(run, "gate").await;
    assert_eq!(gate.status, StepStatus::Succeeded);
    let decision = gate.approval.unwrap().decision.unwrap();
    assert_eq!(
        (
            decision.approved,
            decision.by.as_str(),
            decision.note.as_deref(),
            decision.at
        ),
        (true, "dominik", Some("ship it"), f.now())
    );

    // Deciding twice, or deciding something that is not waiting, is a conflict.
    assert!(matches!(
        f.svc.approve(run, "dominik", None).await,
        Err(AutomationError::Conflict(_))
    ));
    assert!(matches!(
        f.svc.reject(WorkflowRunId::new(), "x", None).await,
        Err(AutomationError::NotFound { .. })
    ));
}

#[tokio::test]
async fn rejection_cancels_the_run_or_follows_on_reject() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();

    let plain = f.create(gated(None, None)).await;
    let run = f.start(&plain, json!({"project": "A"})).await;
    f.tick().await;
    let rejected = f
        .svc
        .reject(run, "dominik", Some("not ready".into()))
        .await
        .unwrap();
    assert_eq!(
        (rejected.status, rejected.error.as_deref()),
        (RunStatus::Cancelled, Some("rejected by dominik: not ready"))
    );
    f.tick().await;
    assert_eq!(f.exec.order(), ["prepare"], "nothing after the gate ran");
    assert_eq!(f.step(run, "gate").await.status, StepStatus::Rejected);
    let done: Vec<Event> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowCompleted)
        .collect();
    assert_eq!(done[0].payload["status"], "cancelled");

    let routed = f.create(gated(Some("apologise"), None)).await;
    let run = f.start(&routed, json!({"project": "B"})).await;
    f.tick().await;
    f.svc
        .reject(run, "dominik", Some("legal said no".into()))
        .await
        .unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let ours: Vec<String> = f
        .exec
        .calls()
        .into_iter()
        .filter(|c| c.ctx.run_id == run)
        .map(|c| c.ctx.step_id)
        .collect();
    assert_eq!(ours, ["prepare", "apologise"]);
    assert_eq!(
        f.exec.of("apologise")[0].params,
        json!({"why": "legal said no"})
    );
}

#[tokio::test]
async fn an_undecided_gate_times_out() {
    let f = Fx::new().await;
    let strict = f.create(gated(None, Some(3600))).await;
    let lenient = f.create(gated(Some("apologise"), Some(3600))).await;
    let a = f.start(&strict, json!({"project": "A"})).await;
    let b = f.start(&lenient, json!({"project": "B"})).await;
    f.tick().await;
    assert_eq!(
        f.run(a).await.wake_at,
        Some(f.now() + Duration::seconds(3600))
    );

    f.advance(Duration::seconds(3599));
    f.tick().await;
    assert_eq!(
        (f.status(a).await, f.status(b).await),
        (RunStatus::WaitingApproval, RunStatus::WaitingApproval)
    );

    f.advance(Duration::seconds(1));
    f.tick().await;
    let failed = f.run(a).await;
    assert_eq!(
        (
            failed.status,
            failed.error.as_deref(),
            failed.failed_step.as_deref()
        ),
        (RunStatus::Failed, Some("approval timed out"), Some("gate"))
    );
    assert_eq!(f.step(a, "gate").await.status, StepStatus::TimedOut);
    assert_eq!(
        f.status(b).await,
        RunStatus::Succeeded,
        "with on_reject, a timeout takes that path"
    );
    assert_eq!(f.exec.of("apologise").len(), 1);
    assert!(matches!(
        f.svc.approve(a, "late", None).await,
        Err(AutomationError::Conflict(_))
    ));
}

#[tokio::test]
async fn a_pending_approval_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f.create(gated(None, None)).await;
    let approve_me = f.start(&wf, json!({"project": "Apollo"})).await;
    let reject_me = f.start(&wf, json!({"project": "Gemini"})).await;
    f.tick().await;
    assert_eq!(f.exec.order(), ["prepare", "prepare"]);

    // The app is closed over the weekend.
    let f = f.restart(&path).await;
    f.advance(Duration::days(2));
    let report = f.svc.recover().await.unwrap();
    assert_eq!(
        report,
        RecoveryReport::default(),
        "waiting runs are not interrupted runs"
    );
    f.tick().await;

    let pending = f.svc.pending_approvals().await.unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|p| (p.run.id, p.approval.prompt.as_str()))
            .collect::<Vec<_>>(),
        [
            (approve_me, "Publish prepare for Apollo?"),
            (reject_me, "Publish prepare for Gemini?")
        ]
    );

    f.svc.approve(approve_me, "dominik", None).await.unwrap();
    f.svc.reject(reject_me, "dominik", None).await.unwrap();

    // Decisions are durable too: restart again before the run continues.
    let f = f.restart(&path).await;
    f.svc.recover().await.unwrap();
    f.tick().await;
    assert_eq!(f.status(approve_me).await, RunStatus::Succeeded);
    assert_eq!(f.status(reject_me).await, RunStatus::Cancelled);
    assert_eq!(
        f.exec.order(),
        ["prepare", "prepare", "publish"],
        "the step before the gate ran once per run, ever"
    );
    assert_eq!(f.exec.of("publish")[0].ctx.run_id, approve_me);
    f.db.close().await;
}

#[tokio::test]
async fn an_unanswered_question_is_asked_again_and_never_approves_itself() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Release",
        vec![
            echo("prepare", json!({})).then("publish"),
            echo("publish", json!({})),
        ],
    );
    let question = ask::AskStep {
        question: "Publish now?".into(),
        if_unanswered: ask::Unanswered::Remind { hours: 24 },
    };
    ask::set(&mut spec, "publish", &question).unwrap();
    let wf = f.create(spec).await;
    let run = f.start(&wf, json!({})).await;
    let mut bus = f.bus.subscribe();
    f.tick().await;
    let first = held_events(&mut bus);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].payload["reminders"], 0);
    let p = &f.svc.pending_approvals().await.unwrap()[0];
    assert_eq!(p.if_unanswered, Some(IfUnanswered::Remind));
    assert_eq!(p.then.as_deref(), Some("publish"));
    assert_eq!(p.approval.prompt, "Publish now?");

    // The emergency stop silences reminders too.
    f.estop.store(true, Ordering::SeqCst);
    f.advance(Duration::hours(25));
    f.tick().await;
    assert!(held_events(&mut bus).is_empty());
    f.estop.store(false, Ordering::SeqCst);

    // However long nobody looked: one reminder, then a full interval.
    f.advance(Duration::days(30));
    f.tick().await;
    f.tick().await;
    let again = held_events(&mut bus);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].payload["reminders"], 1);
    f.advance(Duration::hours(24));
    f.tick().await;
    assert_eq!(held_events(&mut bus)[0].payload["reminders"], 2);

    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert_eq!(f.exec.order(), ["prepare"], "waiting never runs the step");
    f.svc.approve(run, "dominik", None).await.unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["prepare", "publish"]);
}

#[tokio::test]
async fn reminders_need_a_sensible_interval() {
    let f = Fx::new().await;
    for timeout_secs in [None, Some(60)] {
        let mut spec = gated(None, timeout_secs);
        for s in &mut spec.steps {
            if let StepKind::Approval { if_unanswered, .. } = &mut s.kind {
                *if_unanswered = IfUnanswered::Remind;
            }
        }
        assert!(matches!(
            f.svc.create(spec).await,
            Err(AutomationError::Invalid(p)) if p.iter().any(|p| p.code == "invalid_reminder")
        ));
    }
}

#[tokio::test]
async fn an_edit_cannot_undo_a_change_saved_in_the_meantime() {
    let f = Fx::new().await;
    let read = f.svc.create(gated(None, None)).await.unwrap();
    let edit = |description: &str| {
        let mut spec = read.spec.clone();
        spec.description = description.into();
        spec
    };

    // Switched to the other state after it was read: no new version exists,
    // but saving the edit would still switch it back.
    let enabled = !read.spec.enabled;
    f.svc.set_enabled(read.id, enabled).await.unwrap();
    assert!(matches!(
        f.svc.update_from(read.clone(), edit("mine")).await,
        Err(AutomationError::Conflict(_))
    ));
    f.svc.set_enabled(read.id, !enabled).await.unwrap();

    // Edited after it was read.
    f.svc.update(read.id, edit("theirs")).await.unwrap();
    assert!(matches!(
        f.svc.update_from(read.clone(), edit("mine")).await,
        Err(AutomationError::Conflict(_))
    ));
    let now = f.svc.get(read.id).await.unwrap();
    assert_eq!((now.version, now.spec.description.as_str()), (2, "theirs"));
    assert_eq!(f.svc.versions(read.id).await.unwrap().len(), 2);
}
