//! Emergency stop, timeouts, cancellation, failures, truncation and audit.

use super::*;

#[tokio::test]
async fn emergency_stop_denies_everything() {
    let f = Fixture::new().await;
    f.write("a.txt", "a");
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = f
        .ctx(&[
            perm::FS_READ,
            perm::FS_WRITE,
            perm::FS_DELETE,
            perm::SHELL_RUN,
        ])
        .with_policy(ApprovalPolicy::AllowWithinLimits)
        .with_emergency_stop(Arc::clone(&stop));

    // Get an approved-but-unused request ready before the stop.
    let gated = ctx.clone().with_policy(ApprovalPolicy::AskForHighRisk);
    let id = f
        .registry
        .invoke(&gated, "fs.delete", json!({"path": "a.txt"}))
        .await
        .approval_id
        .unwrap();
    f.registry
        .approvals()
        .approve(id, "owner", None)
        .await
        .unwrap();

    stop.store(true, Ordering::SeqCst);
    for (tool, args) in [
        ("fs.read", json!({"path": "a.txt"})),
        ("fs.write", json!({"path": "b.txt", "content": "b"})),
        ("fs.delete", json!({"path": "a.txt"})),
        ("shell.run", json!({"command": "cargo --version"})),
    ] {
        let r = f.registry.invoke(&ctx, tool, args).await;
        assert_eq!(
            r.status,
            ToolStatus::Denied,
            "{tool} must be denied during an emergency stop"
        );
        let e = r.error.unwrap();
        assert_eq!(e.code, "policy_denied");
        assert!(e.message.contains("emergency stop"));
    }
    assert!(!f.path("b.txt").exists());

    // Even an already approved action is frozen, and stays approved for later.
    let r = f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(r.error.unwrap().message.contains("emergency stop"));
    assert!(f.path("a.txt").exists());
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

    // No approval requests were created while stopped.
    assert!(
        f.registry
            .approvals()
            .list_pending(None)
            .await
            .unwrap()
            .is_empty()
    );
    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r.decision == AuditDecision::DeniedPolicy)
            .count(),
        5
    );

    // Lifting the stop restores normal operation.
    stop.store(false, Ordering::SeqCst);
    assert!(
        f.registry
            .invoke(&ctx, "fs.read", json!({"path": "a.txt"}))
            .await
            .is_success()
    );
    assert!(f.registry.invoke_approved(&ctx, id).await.is_success());
    assert!(!f.path("a.txt").exists());
}

#[tokio::test]
async fn a_tool_that_overruns_its_timeout_is_stopped() {
    let mut f = Fixture::new().await;
    let (slow, runs) = Probe::new(
        "test.slow",
        RiskLevel::Low,
        Behaviour::Sleep(Duration::from_secs(60)),
    );
    f.registry.register(slow).unwrap();
    let ctx = f.ctx(PROBE);

    let started = Instant::now();
    let r = f.registry.invoke(&ctx, "test.slow", json!({})).await;
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(r.status, ToolStatus::Error);
    assert_eq!(r.error.unwrap().code, "timeout");
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    // The context can only tighten the limit.
    let tight = ctx.clone().with_timeout(Duration::from_millis(100));
    let started = Instant::now();
    let r = f.registry.invoke(&tight, "test.slow", json!({})).await;
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(r.error.unwrap().code, "timeout");
    let loose = ctx.clone().with_timeout(Duration::from_secs(3600));
    let started = Instant::now();
    let r = f.registry.invoke(&loose, "test.slow", json!({})).await;
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a looser context limit must not extend the tool's own"
    );
    assert_eq!(r.error.unwrap().code, "timeout");

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|r| r.outcome == AuditOutcome::Timeout && r.decision == AuditDecision::Allowed)
    );
}

#[tokio::test]
async fn cancellation_stops_a_running_tool() {
    let mut f = Fixture::new().await;
    let (mut slow, _) = Probe::new(
        "test.slow",
        RiskLevel::Low,
        Behaviour::Sleep(Duration::from_secs(60)),
    );
    slow.descriptor.timeout = Duration::from_secs(120);
    f.registry.register(slow).unwrap();
    let ctx = f.ctx(PROBE);
    let cancel = ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let r = f.registry.invoke(&ctx, "test.slow", json!({})).await;
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(r.error.unwrap().code, "cancelled");
    assert_eq!(
        f.registry.audit().for_run(ctx.run_id).await.unwrap()[0].outcome,
        AuditOutcome::Cancelled
    );
}

#[tokio::test]
async fn tool_failures_and_panics_become_error_results() {
    let mut f = Fixture::new().await;
    let (panics, _) = Probe::new("test.panic", RiskLevel::Low, Behaviour::Panic);
    let (assess_panics, assess_runs) = Probe::new(
        "test.assess_panic",
        RiskLevel::Low,
        Behaviour::PanicInAssess,
    );
    let (fails, _) = Probe::new("test.fail", RiskLevel::Low, Behaviour::Fail);
    let (echo, _) = Probe::new("test.echo", RiskLevel::Low, Behaviour::Echo);
    for p in [panics, assess_panics, fails, echo] {
        f.registry.register(p).unwrap();
    }
    let ctx = f.ctx(PROBE);

    let r = f.registry.invoke(&ctx, "test.panic", json!({})).await;
    assert_eq!(r.status, ToolStatus::Error);
    let e = r.error.unwrap();
    assert_eq!(e.code, "panicked");
    assert!(e.message.contains("tool exploded"));

    let r = f
        .registry
        .invoke(&ctx, "test.assess_panic", json!({}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.unwrap().code, "panicked");
    assert_eq!(assess_runs.load(Ordering::SeqCst), 0);

    let r = f.registry.invoke(&ctx, "test.fail", json!({})).await;
    assert_eq!(r.status, ToolStatus::Error);
    let e = r.error.clone().unwrap();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("execution", "it did not work")
    );
    assert_eq!(r.render_for_model(), "ERROR [execution]: it did not work");

    // The registry is unharmed.
    let r = f
        .registry
        .invoke(&ctx, "test.echo", json!({"msg": "still alive"}))
        .await;
    assert_eq!(r.content, "still alive");

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    let outcomes: Vec<AuditOutcome> = rows.iter().map(|r| r.outcome).collect();
    assert_eq!(
        outcomes,
        vec![
            AuditOutcome::Error,
            AuditOutcome::NotRun,
            AuditOutcome::Error,
            AuditOutcome::Success
        ]
    );
    assert_eq!(rows[0].error_code.as_deref(), Some("panicked"));
}

#[tokio::test]
async fn oversized_output_is_truncated_with_a_marker() {
    let mut f = Fixture::new().await;
    let (big, _) = Probe::new("test.big", RiskLevel::Low, Behaviour::Big(500_000));
    f.registry.register(big).unwrap();
    let ctx = f.ctx(PROBE);
    let r = f.registry.invoke(&ctx, "test.big", json!({})).await;
    assert!(r.is_success());
    assert!(r.truncated);
    assert!(r.content.starts_with(&"x".repeat(1024)));
    assert!(
        r.content
            .ends_with("[... output truncated: showing first 1024 of 500000 bytes ...]"),
        "{}",
        &r.content[1000..]
    );
    assert!(r.content.len() < 1200);
    assert_eq!(
        r.data["truncated"], true,
        "oversized structured data is dropped, not passed through"
    );

    let row = &f.registry.audit().for_run(ctx.run_id).await.unwrap()[0];
    assert!(row.truncated);
    assert_eq!(row.output_bytes as usize, r.content.len());
}

#[tokio::test]
async fn every_invocation_writes_an_audit_row() {
    let f = Fixture::new().await;
    let ctx = f
        .open_ctx(&[perm::FS_WRITE, perm::FS_EDIT, perm::FS_READ])
        .with_company(CompanyId::new())
        .with_task(aai_core::id::TaskId::new());
    let secret_content = "the launch code is 0000";
    let args = json!({"path": "src/new.rs", "content": secret_content});
    let ok = f.registry.invoke(&ctx, "fs.write", args.clone()).await;
    assert!(ok.is_success());
    let failed = f
        .registry
        .invoke(
            &ctx,
            "fs.edit",
            json!({"path": "src/new.rs", "old_string": "absent", "new_string": "x"}),
        )
        .await;
    assert_eq!(failed.status, ToolStatus::Error);
    let denied = f
        .registry
        .invoke(&ctx, "fs.delete", json!({"path": "src/new.rs"}))
        .await;
    assert_eq!(denied.status, ToolStatus::Denied);

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 3);

    let w = &rows[0];
    assert_eq!(w.id, ok.invocation_id);
    assert_eq!(
        (w.tool.as_str(), w.tool_version.as_deref()),
        ("fs.write", Some("1.0.0"))
    );
    assert_eq!(w.employee_id, ctx.employee_id);
    assert_eq!(w.company_id, ctx.company_id);
    assert_eq!(w.task_id, ctx.task_id);
    assert_eq!(w.args_digest, args_digest(&args));
    assert_eq!(
        (w.decision, w.outcome),
        (AuditDecision::Allowed, AuditOutcome::Success)
    );
    assert_eq!(
        (w.risk, w.effect),
        (Some(RiskLevel::Medium), Some(Effect::Write))
    );
    assert_eq!(w.files_modified, vec!["src/new.rs"]);
    assert_eq!(
        w.summary,
        format!("write src/new.rs ({} bytes)", secret_content.len())
    );
    assert!(w.error.is_none());

    let e = &rows[1];
    assert_eq!(
        (e.decision, e.outcome),
        (AuditDecision::Allowed, AuditOutcome::Error)
    );
    assert_eq!(e.error_code.as_deref(), Some("execution"));
    assert!(e.error.as_deref().unwrap().contains("not found"));

    let d = &rows[2];
    assert_eq!(
        (d.decision, d.outcome),
        (AuditDecision::DeniedPermission, AuditOutcome::NotRun)
    );

    // Arguments are never stored verbatim in the audit table.
    let dump: Vec<(String,)> = sqlx::query_as(
        "SELECT summary || ' ' || COALESCE(error, '') || ' ' || args_digest FROM tool_audit",
    )
    .fetch_all(f.db.pool())
    .await
    .unwrap();
    assert_eq!(dump.len(), 3);
    assert!(dump.iter().all(|(text,)| !text.contains("launch code")));

    assert_eq!(f.registry.audit().recent(10).await.unwrap().len(), 3);
    assert_eq!(
        f.registry
            .audit()
            .for_employee(ctx.employee_id, 10)
            .await
            .unwrap()[0]
            .id,
        denied.invocation_id
    );
    assert_eq!(
        f.registry
            .audit()
            .get(ok.invocation_id)
            .await
            .unwrap()
            .unwrap()
            .tool,
        "fs.write"
    );
}
