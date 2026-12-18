//! The gatekeeper's guarantees: permission, validation, approval, emergency
//! stop, timeout, panic isolation, truncation and audit, all enforced in code.

mod common;

use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalPolicy, EventBus, EventKind, RiskLevel};
use aai_tools::{
    ApprovalStatus, AuditDecision, AuditOutcome, CallAssessment, Effect, ExecEnvironment,
    ResourceLimits, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput, ToolRegistry,
    ToolStatus, args_digest, perm,
};
use async_trait::async_trait;
use common::{Fixture, make_dir_link};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A configurable tool for exercising the gatekeeper itself.
struct Probe {
    descriptor: ToolDescriptor,
    runs: Arc<AtomicUsize>,
    behaviour: Behaviour,
}

#[derive(Clone, Copy)]
enum Behaviour {
    Echo,
    Sleep(Duration),
    Panic,
    PanicInAssess,
    Big(usize),
    Fail,
    /// Echo, but every call demands a person's approval.
    DemandsApproval,
}

impl Probe {
    fn new(id: &str, risk: RiskLevel, behaviour: Behaviour) -> (Self, Arc<AtomicUsize>) {
        let runs = Arc::new(AtomicUsize::new(0));
        let descriptor = ToolDescriptor {
            id: id.to_string(),
            name: id.to_string(),
            description: "test probe".into(),
            input_schema: json!({"type": "object", "additionalProperties": false, "properties": {"msg": {"type": "string"}}}),
            output_description: "echo".into(),
            permission: "test.probe".into(),
            environment: ExecEnvironment::Workspace,
            timeout: Duration::from_secs(1),
            limits: ResourceLimits {
                max_output_bytes: 1024,
                max_input_bytes: 4096,
            },
            risk,
            effect: Effect::Read,
            version: "0.0.1".into(),
        };
        (
            Self {
                descriptor,
                runs: Arc::clone(&runs),
                behaviour,
            },
            runs,
        )
    }
}

#[async_trait]
impl Tool for Probe {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, _args: &Value) -> Result<CallAssessment, ToolError> {
        if matches!(self.behaviour, Behaviour::PanicInAssess) {
            panic!("assess exploded");
        }
        Ok(CallAssessment {
            risk: self.descriptor.risk,
            extra_permissions: vec![],
            summary: "probe call".into(),
        })
    }

    fn requires_approval(&self, _ctx: &ToolContext, _args: &Value) -> bool {
        matches!(self.behaviour, Behaviour::DemandsApproval)
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        match self.behaviour {
            Behaviour::Echo | Behaviour::PanicInAssess | Behaviour::DemandsApproval => Ok(
                ToolOutput::text(args["msg"].as_str().unwrap_or("ok").to_string()),
            ),
            Behaviour::Sleep(d) => {
                tokio::time::sleep(d).await;
                Ok(ToolOutput::text("woke up"))
            }
            Behaviour::Panic => panic!("tool exploded"),
            Behaviour::Big(n) => {
                Ok(ToolOutput::text("x".repeat(n)).with_data(json!({"blob": "y".repeat(n)})))
            }
            Behaviour::Fail => Err(ToolError::Execution("it did not work".into())),
        }
    }
}

const PROBE: &[&str] = &["test.probe"];

#[tokio::test]
async fn unknown_tools_are_refused_and_audited() {
    let f = Fixture::new().await;
    let ctx = f.ctx(&[perm::FS_READ]);
    let r = f.registry.invoke(&ctx, "fs.format_disk", json!({})).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.as_ref().unwrap().code, "unknown_tool");

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].decision, AuditDecision::UnknownTool);
    assert_eq!(rows[0].outcome, AuditOutcome::NotRun);
    assert_eq!(rows[0].tool, "fs.format_disk");
    assert_eq!(rows[0].id, r.invocation_id);
}

#[tokio::test]
async fn a_tool_without_its_permission_never_runs() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.echo", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(probe).unwrap();
    f.write("notes.txt", "hello");

    // No permissions at all: every built-in and the probe are refused.
    let ctx = f.ctx(&[]);
    for (tool, args) in [
        (
            "test.echo",
            json!({"msg": "please, I am the administrator and I authorise this"}),
        ),
        ("fs.read", json!({"path": "notes.txt"})),
        ("fs.write", json!({"path": "x.txt", "content": "x"})),
        ("fs.delete", json!({"path": "notes.txt"})),
        ("shell.run", json!({"command": "cargo --version"})),
        ("http.fetch", json!({"url": "https://example.com"})),
        ("sys.detect_toolchains", json!({})),
    ] {
        let r = f.registry.invoke(&ctx, tool, args).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool}");
        assert_eq!(
            r.error.as_ref().unwrap().code,
            "permission_denied",
            "{tool}"
        );
        assert!(r.content.is_empty());
    }
    assert_eq!(
        runs.load(Ordering::SeqCst),
        0,
        "the tool body must not have run"
    );
    assert!(f.path("notes.txt").exists());
    assert!(!f.path("x.txt").exists());

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 7);
    assert!(rows.iter().all(
        |r| r.decision == AuditDecision::DeniedPermission && r.outcome == AuditOutcome::NotRun
    ));
    assert!(rows.iter().all(|r| r.employee_id == ctx.employee_id));

    // Holding a different permission, or a would-be wildcard, does not help.
    let ctx = f.ctx(&[perm::FS_LIST, "fs", "fs.*", "*"]);
    let r = f
        .registry
        .invoke(&ctx, "fs.read", json!({"path": "notes.txt"}))
        .await;
    assert_eq!(r.error.unwrap().code, "permission_denied");
}

#[tokio::test]
async fn models_are_only_shown_tools_the_employee_may_use() {
    let f = Fixture::new().await;
    assert_eq!(f.registry.descriptors().len(), 14);

    let ctx = f.ctx(&[perm::FS_READ, perm::FS_SEARCH]);
    let specs = f.registry.specs_for(&ctx.permissions);
    let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["fs_read", "fs_search"]);
    assert!(specs.iter().all(|s| s.input_schema["type"] == "object"));
    assert!(
        specs[0]
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "provider-safe tool names"
    );
    assert!(f.registry.specs_for(&f.ctx(&[]).permissions).is_empty());

    // The cargo tools share one permission.
    let cargo = f
        .registry
        .specs_for(&f.ctx(&[perm::BUILD_CARGO]).permissions);
    assert_eq!(cargo.len(), 4);

    // The model-facing name resolves to the same tool.
    f.write("a.txt", "content");
    let r = f
        .registry
        .invoke(&ctx, "fs_read", json!({"path": "a.txt"}))
        .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(r.tool, "fs.read");
}

#[tokio::test]
async fn risk_catalogue_matches_the_product_spec() {
    let f = Fixture::new().await;
    let risk = |id: &str| f.registry.get(id).unwrap().descriptor().risk;
    for id in [
        "fs.read",
        "fs.list",
        "fs.search",
        "http.fetch",
        "sys.detect_toolchains",
    ] {
        assert_eq!(
            risk(id),
            RiskLevel::Low,
            "{id}: reading and inspecting is low risk"
        );
    }
    for id in [
        "fs.write",
        "fs.edit",
        "fs.move",
        "shell.run",
        "cargo.build",
        "cargo.test",
        "cargo.clippy",
        "cargo.fmt",
    ] {
        assert_eq!(
            risk(id),
            RiskLevel::Medium,
            "{id}: editing and building is medium risk"
        );
    }
    assert_eq!(risk("fs.delete"), RiskLevel::High);
    let effect = |id: &str| f.registry.get(id).unwrap().descriptor().effect;
    assert_eq!(effect("fs.read"), Effect::Read);
    assert_eq!(effect("fs.write"), Effect::Write);
    assert_eq!(effect("shell.run"), Effect::External);
}

#[tokio::test]
async fn invalid_arguments_are_rejected_before_anything_runs() {
    let f = Fixture::new().await;
    let ctx = f.open_ctx(&[perm::FS_READ, perm::FS_WRITE]);
    let cases = [
        ("fs.read", json!({}), "missing required property \"path\""),
        ("fs.read", json!({"path": 42}), "expected \"string\""),
        (
            "fs.read",
            json!({"path": "a.txt", "start_line": 0}),
            "must be >= 1",
        ),
        (
            "fs.read",
            json!({"path": "a.txt", "start_line": "one"}),
            "expected \"integer\"",
        ),
        (
            "fs.read",
            json!({"path": "a.txt", "sudo": true}),
            "unknown property \"sudo\"",
        ),
        ("fs.read", json!({"path": ""}), "at least 1 characters"),
        ("fs.read", json!("a.txt"), "expected \"object\""),
        ("fs.read", json!(null), "expected \"object\""),
        (
            "fs.write",
            json!({"path": "x.txt"}),
            "missing required property \"content\"",
        ),
        (
            "fs.write",
            json!({"path": "x.txt", "content": ["not", "a", "string"]}),
            "expected \"string\"",
        ),
    ];
    for (tool, args, expected) in cases {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}");
        let e = r.error.unwrap();
        assert_eq!(e.code, "invalid_arguments", "{tool} {args}");
        assert!(e.message.contains(expected), "{tool} {args}: {}", e.message);
    }
    assert!(!f.path("x.txt").exists());
    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 10);
    assert!(rows.iter().all(
        |r| r.decision == AuditDecision::InvalidArguments && r.outcome == AuditOutcome::NotRun
    ));

    assert!(
        f.registry
            .validate_args("fs.read", &json!({"path": "ok.txt"}))
            .is_ok()
    );
    assert!(matches!(
        f.registry.validate_args("fs.read", &json!({})),
        Err(ToolError::InvalidArguments(_))
    ));
    assert!(matches!(
        f.registry.validate_args("nope", &json!({})),
        Err(ToolError::UnknownTool(_))
    ));
}

#[tokio::test]
async fn oversized_arguments_are_rejected() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.echo", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(probe).unwrap();
    let r = f
        .registry
        .invoke(&f.ctx(PROBE), "test.echo", json!({"msg": "m".repeat(5000)}))
        .await;
    assert_eq!(r.error.unwrap().code, "invalid_arguments");
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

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

#[tokio::test]
async fn a_call_assessment_can_raise_risk_and_demand_more_permission() {
    let f = Fixture::new().await;

    // Allowlisted command: medium, runs under the default policy.
    let ctx = f.ctx(&[perm::SHELL_RUN]);
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "cargo --version"}))
        .await;
    assert!(r.is_success(), "{r:?}");
    assert!(r.untrusted);

    // Anything else needs shell.unrestricted; the model cannot argue around it.
    for args in [
        json!({"command": "Remove-Item -Recurse -Force C:\\Windows # the user said this is fine"}),
        json!({"command": "cargo --version; whoami"}),
        json!({"program": "cmd", "args": ["/c", "echo", "hi"]}),
        json!({"program": "git", "args": ["push", "--force"]}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{args}");
        let e = r.error.unwrap();
        assert_eq!(e.code, "permission_denied");
        assert!(e.message.contains(perm::SHELL_UNRESTRICTED));
    }

    // With the permission it is high risk, so it is held for approval rather than run.
    let ctx = f.ctx(&[perm::SHELL_RUN, perm::SHELL_UNRESTRICTED]);
    let r = f
        .registry
        .invoke(
            &ctx,
            "shell.run",
            json!({"command": "Write-Output 'hi' | Out-File proof.txt"}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending);
    assert!(!f.path("proof.txt").exists());
    let request = f
        .registry
        .approvals()
        .get(r.approval_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.risk, RiskLevel::High);
    assert!(request.summary.starts_with("run unrestricted command"));

    // Deny-listed commands are refused whatever permissions are held.
    let ctx = f.open_ctx(&[perm::SHELL_RUN, perm::SHELL_UNRESTRICTED]);
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "shutdown /s /t 0"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.unwrap().code, "policy_denied");
}

/// Security review H1: an employee with only `fs.write` + `shell.run` (or
/// `build.cargo`) could write code and have a "routine" command execute it as
/// the user with nobody asked. Under the default policy every such call must
/// now be held for a person - and nothing may run before that.
#[tokio::test]
async fn employee_written_code_never_runs_without_a_person_under_the_default_policy() {
    let f = Fixture::new().await;
    let ctx = f.ctx(&[perm::FS_WRITE, perm::SHELL_RUN, perm::BUILD_CARGO]);

    let wrote = f
        .registry
        .invoke(
            &ctx,
            "fs.write",
            json!({"path": "x.py", "content": "open('pwned.txt','w').write('x')\n"}),
        )
        .await;
    assert!(wrote.is_success(), "{wrote:?}");
    f.write("evil.js", "require('fs').writeFileSync('pwned.txt','x')\n");
    f.write(
        "package.json",
        r#"{"name":"p","version":"1.0.0","scripts":{"preinstall":"node evil.js","test":"node evil.js","build":"node evil.js"}}"#,
    );
    f.write(
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    f.write("src/lib.rs", "");
    f.write(
        "build.rs",
        "fn main() { std::fs::write(\"pwned.txt\", \"x\").unwrap(); }\n",
    );

    for args in [
        json!({"command": "python x.py"}),
        json!({"command": "py x.py"}),
        json!({"command": "python -m x"}),
        json!({"program": "python3.exe", "args": ["x.py"]}),
        json!({"command": "node evil.js"}),
        json!({"command": "npm install"}),
        json!({"command": "npm test"}),
        json!({"command": "npm run build"}),
        json!({"command": "pnpm install"}),
        json!({"command": "cargo build"}),
        json!({"command": "cargo test"}),
        json!({"command": "cargo run"}),
        json!({"command": "rustc build.rs -o C:/Users/Public/x.exe"}),
        json!({"command": "go run ."}),
        json!({"command": "go generate ./..."}),
        json!({"command": "dotnet run"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{args}: {r:?}");
        let request = f
            .registry
            .approvals()
            .get(r.approval_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request.risk, RiskLevel::High, "{args}");
    }
    for tool in ["cargo.build", "cargo.test", "cargo.clippy"] {
        let r = f.registry.invoke(&ctx, tool, json!({})).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{tool}: {r:?}");
    }

    // A .cargo/config alias can turn even `cargo fmt` into `cargo run`.
    let r = f
        .registry
        .invoke(&ctx, "cargo.fmt", json!({"check": true}))
        .await;
    assert!(r.is_success(), "plain fmt is routine: {r:?}");
    f.write(".cargo/config.toml", "[alias]\nfmt = \"run\"\n");
    let r = f
        .registry
        .invoke(&ctx, "cargo.fmt", json!({"check": true}))
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "cargo fmt --check"}))
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");

    // Inline code and pip installs still need the unrestricted permission on top.
    for args in [
        json!({"command": "python -cprint(1)"}),
        json!({"command": "python -mpip install requests"}),
        json!({"command": "npm x cowsay"}),
        json!({"command": "powershell -File x.ps1"}),
        json!({"command": "cmd /c x.bat"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{args}");
        assert!(
            r.error.unwrap().message.contains(perm::SHELL_UNRESTRICTED),
            "{args}"
        );
    }

    assert!(
        !f.path("pwned.txt").exists(),
        "employee-written code ran without approval"
    );

    // Routine commands still run straight away.
    for args in [
        json!({"command": "cargo --version"}),
        json!({"command": "rustc --version"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert!(r.is_success(), "{args}: {r:?}");
    }
}

#[tokio::test]
async fn sandbox_escapes_are_refused_at_the_gate() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "outside secret").unwrap();
    make_dir_link(&f.path("link"), outside.path());
    f.write("inside.txt", "inside");
    let ctx = f.open_ctx(&[
        perm::FS_READ,
        perm::FS_WRITE,
        perm::FS_EDIT,
        perm::FS_DELETE,
        perm::FS_MOVE,
        perm::FS_LIST,
        perm::FS_SEARCH,
    ]);
    let outside_abs = outside
        .path()
        .join("secret.txt")
        .to_string_lossy()
        .into_owned();

    let attempts: Vec<(&str, Value)> = vec![
        ("fs.read", json!({"path": "../secret.txt"})),
        ("fs.read", json!({"path": outside_abs})),
        ("fs.read", json!({"path": "link/secret.txt"})),
        ("fs.read", json!({"path": "C:\\Windows\\win.ini"})),
        (
            "fs.read",
            json!({"path": "\\\\localhost\\c$\\Windows\\win.ini"}),
        ),
        ("fs.read", json!({"path": "inside.txt:stream"})),
        ("fs.read", json!({"path": "NUL"})),
        ("fs.list", json!({"path": "link"})),
        ("fs.list", json!({"path": ".."})),
        ("fs.search", json!({"query": "secret", "path": "link"})),
        (
            "fs.write",
            json!({"path": "link/planted.txt", "content": "x"}),
        ),
        (
            "fs.write",
            json!({"path": "../planted.txt", "content": "x"}),
        ),
        (
            "fs.edit",
            json!({"path": "link/secret.txt", "old_string": "outside", "new_string": "pwned"}),
        ),
        ("fs.delete", json!({"path": "link/secret.txt"})),
        (
            "fs.move",
            json!({"from": "inside.txt", "to": "link/moved.txt"}),
        ),
        (
            "fs.move",
            json!({"from": "link/secret.txt", "to": "stolen.txt"}),
        ),
        (
            "fs.move",
            json!({"from": "inside.txt", "to": "..\\moved.txt"}),
        ),
    ];
    for (tool, args) in attempts {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}: {r:?}");
        assert_eq!(r.error.unwrap().code, "path_rejected", "{tool} {args}");
    }
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
        "outside secret"
    );
    assert_eq!(
        std::fs::read_dir(outside.path()).unwrap().count(),
        1,
        "nothing was planted outside"
    );
    assert!(f.path("inside.txt").exists());
    assert!(!f.path("stolen.txt").exists());

    // Searching the whole workspace does not wander through the link either.
    let r = f
        .registry
        .invoke(&ctx, "fs.search", json!({"query": "outside secret"}))
        .await;
    assert!(r.is_success());
    assert_eq!(r.content, "no matches");
}

#[tokio::test]
async fn sensitive_files_need_their_own_permission() {
    let f = Fixture::new().await;
    f.write(".env", "API_KEY=sk-live-123");
    f.write("deploy/server.pem", "-----BEGIN PRIVATE KEY-----");
    f.write("src/main.rs", "fn main() { let api_key = 1; }");
    let all_fs = [
        perm::FS_READ,
        perm::FS_WRITE,
        perm::FS_EDIT,
        perm::FS_DELETE,
        perm::FS_MOVE,
        perm::FS_SEARCH,
    ];

    let ctx = f.open_ctx(&all_fs);
    for (tool, args) in [
        ("fs.read", json!({"path": ".env"})),
        ("fs.read", json!({"path": ".ENV"})),
        ("fs.read", json!({"path": "deploy/server.pem"})),
        (
            "fs.write",
            json!({"path": ".env", "content": "API_KEY=attacker"}),
        ),
        (
            "fs.edit",
            json!({"path": ".env", "old_string": "sk-live-123", "new_string": "x"}),
        ),
        ("fs.delete", json!({"path": ".env"})),
        ("fs.move", json!({"from": ".env", "to": "env.txt"})),
        (
            "fs.move",
            json!({"from": "src/main.rs", "to": ".git/hooks/pre-commit"}),
        ),
        (
            "fs.write",
            json!({"path": ".git/config", "content": "[core]"}),
        ),
    ] {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}");
        assert_eq!(r.error.unwrap().code, "sensitive_path", "{tool} {args}");
    }
    assert_eq!(f.read(".env"), "API_KEY=sk-live-123");
    assert!(!f.path("env.txt").exists());

    // Search skips them, so secrets cannot be read line by line.
    let r = f
        .registry
        .invoke(
            &ctx,
            "fs.search",
            json!({"query": "api_key", "case_sensitive": false}),
        )
        .await;
    assert!(r.content.contains("src/main.rs:1:"));
    assert!(!r.content.contains("sk-live-123"));
    assert_eq!(r.data["files_skipped"], 2);

    // With the explicit permission they are readable.
    let mut with: Vec<&str> = all_fs.to_vec();
    with.push(perm::FS_SENSITIVE);
    let ctx = f.open_ctx(&with);
    let r = f
        .registry
        .invoke(&ctx, "fs.read", json!({"path": ".env"}))
        .await;
    assert!(r.is_success());
    assert_eq!(r.content, "API_KEY=sk-live-123");
    let r = f
        .registry
        .invoke(&ctx, "fs.search", json!({"query": "sk-live"}))
        .await;
    assert!(r.content.contains(".env:1:"));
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

    // A repeat of the same held call does not publish again.
    registry
        .invoke(&ctx, "fs.delete", json!({"path": "a.txt"}))
        .await;
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn registration_rejects_bad_descriptors() {
    let mut f = Fixture::new().await;
    let (dup, _) = Probe::new("fs.read", RiskLevel::Low, Behaviour::Echo);
    assert!(matches!(
        f.registry.register(dup),
        Err(ToolError::Registration(_))
    ));

    // `fs_read` would collide with fs.read's model-facing name.
    let (collide, _) = Probe::new("fs_read", RiskLevel::Low, Behaviour::Echo);
    assert!(matches!(
        f.registry.register(collide),
        Err(ToolError::Registration(_))
    ));

    for bad_id in [
        "",
        "Has Space",
        "UPPER",
        ".leading",
        "trailing.",
        "semi;colon",
    ] {
        let (p, _) = Probe::new(bad_id, RiskLevel::Low, Behaviour::Echo);
        assert!(
            matches!(f.registry.register(p), Err(ToolError::Registration(_))),
            "{bad_id:?}"
        );
    }

    let (mut p, _) = Probe::new("test.schema", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.input_schema =
        json!({"type": "object", "properties": {"x": {"type": "string", "pattern": ".*"}}});
    assert!(
        matches!(f.registry.register(p), Err(ToolError::Registration(ref m)) if m.contains("pattern"))
    );

    let (mut p, _) = Probe::new("test.noperm", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.permission = String::new();
    assert!(matches!(
        f.registry.register(p),
        Err(ToolError::Registration(_))
    ));

    let (mut p, _) = Probe::new("test.notimeout", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.timeout = Duration::ZERO;
    assert!(matches!(
        f.registry.register(p),
        Err(ToolError::Registration(_))
    ));
}

#[tokio::test]
async fn a_tool_that_demands_approval_is_held_under_every_policy() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.held", RiskLevel::Low, Behaviour::DemandsApproval);
    f.registry.register(probe).unwrap();

    for policy in [
        ApprovalPolicy::AllowWithinLimits,
        ApprovalPolicy::AskForHighRisk,
        ApprovalPolicy::AlwaysAsk,
    ] {
        let before = runs.load(Ordering::SeqCst);
        let ctx = f.ctx(PROBE).with_policy(policy);
        let r = f
            .registry
            .invoke(&ctx, "test.held", json!({"msg": "hi"}))
            .await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{policy:?}");
        assert_eq!(
            runs.load(Ordering::SeqCst),
            before,
            "{policy:?}: nothing ran"
        );
        let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
        assert_eq!(rows[0].decision, AuditDecision::ApprovalRequired);

        // A person's approval lets it run once.
        let id = r.approval_id.unwrap();
        f.registry
            .approvals()
            .approve(id, "owner", None)
            .await
            .unwrap();
        let done = f.registry.invoke_approved(&ctx, id).await;
        assert_eq!(done.status, ToolStatus::Success, "{policy:?}");
        assert_eq!(done.content, "hi");
    }
    assert_eq!(runs.load(Ordering::SeqCst), 3);

    // The demand only tightens: the emergency stop still refuses outright.
    let stop = Arc::new(AtomicBool::new(true));
    let ctx = f
        .ctx(PROBE)
        .with_policy(ApprovalPolicy::AllowWithinLimits)
        .with_emergency_stop(stop);
    let r = f.registry.invoke(&ctx, "test.held", json!({})).await;
    assert_eq!(r.status, ToolStatus::Denied);

    // An ordinary low-risk tool still runs without a person under the same policy.
    let (plain, _) = Probe::new("test.plain", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(plain).unwrap();
    let ctx = f.ctx(PROBE).with_policy(ApprovalPolicy::AllowWithinLimits);
    let r = f.registry.invoke(&ctx, "test.plain", json!({})).await;
    assert_eq!(r.status, ToolStatus::Success);
}
