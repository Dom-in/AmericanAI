//! Tool calls held for a person's approval.

use super::*;

#[tokio::test]
async fn a_held_call_stops_the_run_until_it_is_decided() {
    let r = rig(vec![Reply::Calls(vec![("d1", "deploy")])]).await;
    let run = held_run(&r).await;

    let awaited = run
        .state
        .awaiting_approval
        .clone()
        .expect("the run records what it waits for");
    assert_eq!(
        (
            awaited.approval_id.as_str(),
            awaited.call_id.as_str(),
            awaited.tool.as_str()
        ),
        ("appr-1", "d1", "deploy")
    );
    assert!(
        run.state
            .status_reason
            .as_deref()
            .unwrap()
            .contains("approve `deploy`")
    );
    assert!(
        AgentStatus::WaitingForApproval.needs_attention()
            && AgentStatus::WaitingForApproval.is_resumable()
    );
    // The model was not asked to carry on without the answer, and the call has no result yet.
    assert_eq!(r.model.requests.lock().len(), 1);
    assert!(
        !r.engine
            .store()
            .messages(run.id)
            .await
            .unwrap()
            .iter()
            .flat_map(|m| &m.content)
            .any(|p| matches!(p, ContentPart::ToolResult { .. }))
    );
    let exec = r
        .engine
        .store()
        .execution(run.id, "d1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::AwaitingApproval);
    assert_eq!(
        exec.result.unwrap().held_for_approval.as_deref(),
        Some("appr-1")
    );

    // Asking it to continue changes nothing while undecided.
    assert!(!r.engine.approval_decided(&run).await.unwrap());
    let again = r.engine.run(run.id).await.unwrap();
    assert_eq!(again.run.status, AgentStatus::WaitingForApproval);
    assert_eq!(r.model.requests.lock().len(), 1);
    assert_eq!(
        r.tools.count("deploy"),
        1,
        "the held call is never executed again by the engine"
    );
    assert_eq!(r.engine.waiting_for_approval().await.unwrap().len(), 1);

    // It survives a restart: it was not mid-execution, so it is not "recovered".
    assert!(r.engine.recover_interrupted().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_approved_call_feeds_its_real_result_back_at_exactly_that_point() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Released."),
    ])
    .await;
    let run = held_run(&r).await;

    let output = ToolOutput::ok("deployed v2.0 to production");
    r.engine
        .resolve_approval(run.id, "appr-1", ApprovalResolution::Approved { output })
        .await
        .unwrap();
    assert!(
        r.engine
            .approval_decided(&r.engine.store().get(run.id).await.unwrap())
            .await
            .unwrap()
    );
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.result.as_deref(), Some("Released."));
    assert!(rep.run.state.awaiting_approval.is_none());
    let reqs = r.model.requests.lock().clone();
    assert_eq!(reqs.len(), 2);
    let shown = results(&reqs[1]);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, "d1");
    assert!(
        shown[0].1.contains("deployed v2.0 to production"),
        "{shown:?}"
    );
    assert_eq!(r.tools.count("deploy"), 1, "no duplicate execution");
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Succeeded
    );

    // A decision is applied once.
    let twice = r
        .engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Rejected { reason: None },
        )
        .await;
    assert!(
        matches!(twice, Err(RuntimeError::NotAwaitingApproval { .. })),
        "{twice:?}"
    );
}

#[tokio::test]
async fn a_rejected_call_is_reported_to_the_model_with_the_reason() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Stopped without deploying."),
    ])
    .await;
    let run = held_run(&r).await;

    r.engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Rejected {
                reason: Some("freeze until Monday".into()),
            },
        )
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    let shown = results(&r.model.requests.lock()[1]);
    assert!(
        shown[0].1.contains("REJECTED") && shown[0].1.contains("freeze until Monday"),
        "{shown:?}"
    );
    assert_eq!(r.tools.count("deploy"), 1);
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Failed
    );
}

#[tokio::test]
async fn unknown_approvals_and_wrong_runs_are_refused() {
    let r = rig(vec![Reply::Calls(vec![("d1", "deploy")])]).await;
    let run = held_run(&r).await;
    let other = r.engine.start(start()).await.unwrap();
    for (id, approval) in [(run.id, "appr-9"), (other.id, "appr-1")] {
        let e = r
            .engine
            .resolve_approval(id, approval, ApprovalResolution::Rejected { reason: None })
            .await;
        assert!(
            matches!(e, Err(RuntimeError::NotAwaitingApproval { .. })),
            "{e:?}"
        );
    }
    let core: aai_core::CoreError = RuntimeError::NotAwaitingApproval {
        run: run.id,
        approval: "x".into(),
    }
    .into();
    assert_eq!(core.code(), "conflict");
}

#[tokio::test]
async fn a_decision_the_engine_was_not_told_about_is_found_through_the_tool_layer() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Done after approval."),
    ])
    .await;
    let run = held_run(&r).await;

    // Decided in the approval store, but `resolve_approval` never called
    // (for example the application stopped in between).
    *r.tools.known.lock() = Some(ApprovalResolution::Approved {
        output: ToolOutput::ok("approved and run (outcome: success)"),
    });
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert!(
        results(&r.model.requests.lock()[1])[0]
            .1
            .contains("outcome: success")
    );
    assert_eq!(r.tools.count("deploy"), 1);
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Succeeded
    );
}

#[tokio::test]
async fn calls_after_a_held_one_wait_with_it_and_run_once_it_is_decided() {
    let r = rig(vec![
        Reply::Calls(vec![
            ("r1", "read_file"),
            ("d1", "deploy"),
            ("r2", "read_file"),
        ]),
        Reply::Say("All done."),
    ])
    .await;
    let run = held_run(&r).await;
    assert_eq!(
        *r.tools.executed.lock(),
        ["read_file", "deploy"],
        "the call after the held one has not run"
    );

    r.engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Approved {
                output: ToolOutput::ok("deployed"),
            },
        )
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        *r.tools.executed.lock(),
        ["read_file", "deploy", "read_file"]
    );
    let shown: Vec<String> = results(&r.model.requests.lock()[1])
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(shown, ["r1", "d1", "r2"], "results in call order");
}
