//! Holding calls for a person and running approved calls exactly once.

use super::*;

#[tokio::test]
async fn approval_flow_pending_then_approved_runs_exactly_once() {
    let f = Fixture::new().await;
    f.write("old.log", "delete me");
    let company = CompanyId::new();
    let ctx = f.ctx(&[perm::FS_DELETE]).with_company(company);
    let args = json!({"path": "old.log"});

    // High risk under the default policy: held, not run.
    let held = f.registry.invoke(&ctx, "fs.delete", args.clone()).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    let approval_id = held.approval_id.expect("an approval request id");
    assert!(held.content.contains("APPROVAL PENDING"));
    assert!(held.content.contains(&approval_id.to_string()));
    assert!(
        f.path("old.log").exists(),
        "nothing may run before approval"
    );

    // The request is persisted with the exact arguments and context.
    let pending = f
        .registry
        .approvals()
        .list_pending(Some(company))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    let request = &pending[0];
    assert_eq!(request.id, approval_id);
    assert_eq!(request.status, ApprovalStatus::Pending);
    assert_eq!(request.tool, "fs.delete");
    assert_eq!(request.arguments, args);
    assert_eq!(request.args_digest, args_digest(&args));
    assert_eq!(request.risk, RiskLevel::High);
    assert_eq!(request.employee_id, ctx.employee_id);
    assert_eq!(request.run_id, ctx.run_id);
    assert_eq!(request.summary, "delete old.log");
    assert!(
        f.registry
            .approvals()
            .list_pending(Some(CompanyId::new()))
            .await
            .unwrap()
            .is_empty()
    );

    // Asking again does not pile up requests, and does not run anything.
    let again = f.registry.invoke(&ctx, "fs.delete", args.clone()).await;
    assert_eq!(again.approval_id, Some(approval_id));
    assert_eq!(
        f.registry
            .approvals()
            .list_pending(None)
            .await
            .unwrap()
            .len(),
        1
    );

    // Still pending: the approved-execution door stays shut.
    let early = f.registry.invoke_approved(&ctx, approval_id).await;
    assert_eq!(early.status, ToolStatus::Denied);
    assert_eq!(early.error.unwrap().code, "approval_state");
    assert!(f.path("old.log").exists());

    // A human approves; only then does it run.
    let approved = f
        .registry
        .approvals()
        .approve(approval_id, "owner@example.com", Some("looks fine"))
        .await
        .unwrap();
    assert_eq!(approved.status, ApprovalStatus::Approved);
    assert_eq!(approved.decided_by.as_deref(), Some("owner@example.com"));
    assert!(f.path("old.log").exists(), "approving is not executing");

    let ran = f.registry.invoke_approved(&ctx, approval_id).await;
    assert_eq!(ran.status, ToolStatus::Success, "{ran:?}");
    assert_eq!(ran.approval_id, Some(approval_id));
    assert_eq!(ran.files_modified, vec!["old.log"]);
    assert!(!f.path("old.log").exists());

    let stored = f
        .registry
        .approvals()
        .get(approval_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, ApprovalStatus::Executed);
    assert_eq!(stored.outcome.as_deref(), Some("success"));
    assert!(stored.executed_at.is_some());

    // Replay: the same approval can never run a second time.
    f.write("old.log", "recreated");
    let replay = f.registry.invoke_approved(&ctx, approval_id).await;
    assert_eq!(replay.status, ToolStatus::Denied);
    assert_eq!(replay.error.unwrap().code, "approval_state");
    assert!(
        f.path("old.log").exists(),
        "a used approval must not delete the recreated file"
    );
    assert!(matches!(
        f.registry
            .approvals()
            .approve(approval_id, "owner", None)
            .await,
        Err(ToolError::ApprovalState(_))
    ));

    // And a fresh identical call needs a fresh approval.
    let fresh = f.registry.invoke(&ctx, "fs.delete", args).await;
    assert_eq!(fresh.status, ToolStatus::ApprovalPending);
    assert_ne!(fresh.approval_id, Some(approval_id));

    // Audit trail: held, held, refused-early, approved-run, refused-replay, held.
    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    let trail: Vec<(AuditDecision, AuditOutcome)> =
        rows.iter().map(|r| (r.decision, r.outcome)).collect();
    assert_eq!(
        trail,
        vec![
            (
                AuditDecision::ApprovalRequired,
                AuditOutcome::PendingApproval
            ),
            (
                AuditDecision::ApprovalRequired,
                AuditOutcome::PendingApproval
            ),
            (AuditDecision::DeniedApproval, AuditOutcome::NotRun),
            (AuditDecision::Approved, AuditOutcome::Success),
            (AuditDecision::DeniedApproval, AuditOutcome::NotRun),
            (
                AuditDecision::ApprovalRequired,
                AuditOutcome::PendingApproval
            ),
        ]
    );
    assert_eq!(rows[3].approval_id, Some(approval_id));
    assert_eq!(rows[3].files_modified, vec!["old.log"]);
}

#[tokio::test]
async fn concurrent_use_of_one_approval_runs_it_once() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.critical", RiskLevel::Critical, Behaviour::Echo);
    f.registry.register(probe).unwrap();
    let ctx = f.ctx(PROBE);
    let held = f
        .registry
        .invoke(&ctx, "test.critical", json!({"msg": "once"}))
        .await;
    let id = held.approval_id.unwrap();
    f.registry
        .approvals()
        .approve(id, "owner", None)
        .await
        .unwrap();

    let (a, b, c) = tokio::join!(
        f.registry.invoke_approved(&ctx, id),
        f.registry.invoke_approved(&ctx, id),
        f.registry.invoke_approved(&ctx, id)
    );
    let successes = [&a, &b, &c].iter().filter(|r| r.is_success()).count();
    assert_eq!(successes, 1, "{a:?}\n{b:?}\n{c:?}");
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_rejected_request_never_runs() {
    let f = Fixture::new().await;
    f.write("keep.txt", "important");
    let ctx = f.ctx(&[perm::FS_DELETE]);
    let held = f
        .registry
        .invoke(&ctx, "fs.delete", json!({"path": "keep.txt"}))
        .await;
    let id = held.approval_id.unwrap();

    let rejected = f
        .registry
        .approvals()
        .reject(id, "owner", Some("no"))
        .await
        .unwrap();
    assert_eq!(rejected.status, ApprovalStatus::Rejected);
    assert_eq!(rejected.decision_note.as_deref(), Some("no"));

    let r = f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(r.error.unwrap().message.contains("rejected"));
    assert!(f.path("keep.txt").exists());

    // A decision is final.
    assert!(matches!(
        f.registry.approvals().approve(id, "owner", None).await,
        Err(ToolError::ApprovalState(_))
    ));
    assert!(matches!(
        f.registry.approvals().reject(id, "owner", None).await,
        Err(ToolError::ApprovalState(_))
    ));
    let r = f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(f.path("keep.txt").exists());
    assert!(
        f.registry
            .approvals()
            .list_pending(None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn approvals_are_bound_to_employee_workspace_and_current_permissions() {
    let f = Fixture::new().await;
    f.write("target.txt", "x");
    let ctx = f.ctx(&[perm::FS_DELETE]);
    let id = f
        .registry
        .invoke(&ctx, "fs.delete", json!({"path": "target.txt"}))
        .await
        .approval_id
        .unwrap();
    f.registry
        .approvals()
        .approve(id, "owner", None)
        .await
        .unwrap();

    // Another employee cannot spend it.
    let mut other = ctx.clone();
    other.employee_id = EmployeeId::new();
    let r = f.registry.invoke_approved(&other, id).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(r.error.unwrap().message.contains("different employee"));

    // Nor can it be redirected at another workspace.
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("target.txt"), "other project").unwrap();
    let mut moved = ctx.clone();
    moved.workspace = aai_tools::Workspace::new(elsewhere.path()).unwrap();
    let r = f.registry.invoke_approved(&moved, id).await;
    assert!(r.error.unwrap().message.contains("different workspace"));
    assert!(elsewhere.path().join("target.txt").exists());

    // Permission revoked since the request: refused.
    let mut revoked = ctx.clone();
    revoked.permissions.revoke(perm::FS_DELETE);
    let r = f.registry.invoke_approved(&revoked, id).await;
    assert_eq!(r.error.unwrap().code, "permission_denied");

    // None of those failed attempts consumed the approval.
    assert_eq!(
        f.registry
            .approvals()
            .get(id)
            .await
            .unwrap()
            .unwrap()
            .status,
        ApprovalStatus::Approved
    );
    assert!(f.path("target.txt").exists());
    let r = f.registry.invoke_approved(&ctx, id).await;
    assert!(r.is_success(), "{r:?}");
    assert!(!f.path("target.txt").exists());

    // Unknown approval ids are refused.
    let r = f
        .registry
        .invoke_approved(&ctx, aai_tools::ApprovalId::new())
        .await;
    assert_eq!(r.error.unwrap().code, "not_found");
    assert!(matches!(
        f.registry
            .approvals()
            .approve(aai_tools::ApprovalId::new(), "owner", None)
            .await,
        Err(ToolError::NotFound { .. })
    ));
    assert!(matches!(
        f.registry.approvals().approve(id, "  ", None).await,
        Err(ToolError::InvalidArguments(_))
    ));
}

#[tokio::test]
async fn policy_levels_decide_what_is_held() {
    let mut f = Fixture::new().await;
    let (critical, critical_runs) =
        Probe::new("test.critical", RiskLevel::Critical, Behaviour::Echo);
    f.registry.register(critical).unwrap();
    f.write("a.txt", "a");
    let perms = &[perm::FS_READ, perm::FS_WRITE, perm::FS_DELETE, "test.probe"];

    // AlwaysAsk: reads run, any change is held.
    let ctx = f.ctx(perms).with_policy(ApprovalPolicy::AlwaysAsk);
    assert!(
        f.registry
            .invoke(&ctx, "fs.read", json!({"path": "a.txt"}))
            .await
            .is_success()
    );
    let r = f
        .registry
        .invoke(&ctx, "fs.write", json!({"path": "b.txt", "content": "b"}))
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending);
    assert!(!f.path("b.txt").exists());

    // AskForHighRisk (default): medium runs, high is held.
    let ctx = f.ctx(perms);
    assert!(
        f.registry
            .invoke(&ctx, "fs.write", json!({"path": "b.txt", "content": "b"}))
            .await
            .is_success()
    );
    assert_eq!(
        f.registry
            .invoke(&ctx, "fs.delete", json!({"path": "b.txt"}))
            .await
            .status,
        ToolStatus::ApprovalPending
    );
    assert!(f.path("b.txt").exists());

    // AllowWithinLimits: high runs, critical is still always held.
    let ctx = f.ctx(perms).with_policy(ApprovalPolicy::AllowWithinLimits);
    assert!(
        f.registry
            .invoke(&ctx, "fs.delete", json!({"path": "b.txt"}))
            .await
            .is_success()
    );
    assert!(!f.path("b.txt").exists());
    assert_eq!(
        f.registry
            .invoke(&ctx, "test.critical", json!({}))
            .await
            .status,
        ToolStatus::ApprovalPending
    );
    assert_eq!(critical_runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn held_calls_publish_an_event() {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(16);
    let mut rx = bus.subscribe();
    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus);
    aai_tools::register_builtins(&mut registry, aai_tools::BuiltinConfig::default()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let permissions: aai_tools::PermissionSet = [perm::FS_DELETE].into_iter().collect();
    let ctx = ToolContext::new(
        aai_core::id::RunId::new(),
        EmployeeId::new(),
        aai_tools::Workspace::new(dir.path()).unwrap(),
    )
    .with_permissions(permissions);

    let r = registry
        .invoke(&ctx, "fs.delete", json!({"path": "a.txt"}))
        .await;
    let event = rx.recv().await.unwrap();
    assert_eq!(event.kind, EventKind::AgentBlocked);
    assert_eq!(event.payload["reason"], "tool_approval_required");
    assert_eq!(event.payload["approval_id"], json!(r.approval_id.unwrap()));
    assert_eq!(event.payload["employee_id"], json!(ctx.employee_id));
    // Held by the approval policy, not by the destructive-command guard.
    assert_eq!(event.payload[aai_tools::HELD_BY_GUARD], false);

    // A repeat of the same held call does not publish again.
    registry
        .invoke(&ctx, "fs.delete", json!({"path": "a.txt"}))
        .await;
    assert!(rx.try_recv().is_err());
}

/// A caller that cannot come back to an approved call gets a refusal, and no
/// question is left behind for the owner.
#[tokio::test]
async fn a_caller_that_cannot_wait_is_refused_instead_of_held() {
    let f = Fixture::new().await;
    f.write("old.log", "keep me");
    let ctx = f
        .ctx(&[perm::FS_DELETE, perm::FS_LIST])
        .with_company(CompanyId::new())
        .refusing_instead_of_holding();
    let out = f
        .registry
        .invoke(&ctx, "fs.delete", json!({"path": "old.log"}))
        .await;
    assert_ne!(out.status, ToolStatus::ApprovalPending);
    assert_eq!(out.error.unwrap().code, "needs_approval");
    assert!(f.path("old.log").exists());
    let asked = f.registry.approvals().list_pending(None).await.unwrap();
    assert!(asked.is_empty());

    // What needs no approval is not affected, and says when files changed.
    let list = f
        .registry
        .invoke(&ctx, "fs.list", json!({"path": "."}))
        .await;
    assert!(list.is_success(), "{}", list.content);
    let entry = &list.data["entries"][0];
    assert_eq!(entry["path"], "old.log");
    assert!(entry["modified"].is_string(), "{entry}");
}
