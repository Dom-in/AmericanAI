//! Standing and run grants in the gatekeeper: the grant check is asked in
//! code, after vetting, and can only loosen a hold into a run. Hard refusals,
//! the emergency stop and one-time-only calls always win.
//!
//! `FakeGrants` stands in for the application's adapter over the security
//! crate's `GrantPolicy` (whose own expiry, revocation and hard-refused rules
//! are tested in aai-security). It keeps grants by tool and exact argument
//! digest, with expiry and revocation, like the real store.

mod common;

use aai_core::id::EmployeeId;
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_tools::{
    ApprovalStatus, Attendance, AuditDecision, CallAssessment, Effect, ExecEnvironment,
    GrantAction, GrantAnswer, GrantCall, GrantCheck, GrantRefusal, ResourceLimits, Tool,
    ToolContext, ToolDescriptor, ToolError, ToolOutput, ToolStatus, args_digest,
};
use async_trait::async_trait;
use chrono::{DateTime, Duration as Days, Utc};
use common::Fixture;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Probe {
    descriptor: ToolDescriptor,
    runs: Arc<AtomicUsize>,
}

fn probe(id: &str, risk: RiskLevel, effect: Effect) -> (Probe, Arc<AtomicUsize>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let descriptor = ToolDescriptor {
        id: id.to_string(),
        name: id.to_string(),
        description: "grant probe".into(),
        input_schema: json!({"type": "object", "additionalProperties": false, "properties": {"msg": {"type": "string"}}}),
        output_description: "echo".into(),
        permission: "test.probe".into(),
        environment: ExecEnvironment::Workspace,
        timeout: Duration::from_secs(5),
        limits: ResourceLimits {
            max_output_bytes: 1024,
            max_input_bytes: 4096,
        },
        risk,
        effect,
        version: "0.0.1".into(),
    };
    let tool = Probe {
        descriptor,
        runs: Arc::clone(&runs),
    };
    (tool, runs)
}

#[async_trait]
impl Tool for Probe {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, _args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(CallAssessment {
            risk: self.descriptor.risk,
            extra_permissions: vec![],
            summary: "probe call".into(),
        })
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::text(
            args["msg"].as_str().unwrap_or("ok").to_string(),
        ))
    }
}

struct FakeGrant {
    id: String,
    tool: String,
    digest: String,
    expires: DateTime<Utc>,
    revoked: bool,
}

#[derive(Default)]
struct FakeGrants {
    grants: Mutex<Vec<FakeGrant>>,
    fail: AtomicBool,
    asked: AtomicUsize,
}

impl FakeGrants {
    fn grant(&self, id: &str, tool: &str, args: &Value, expires: DateTime<Utc>) {
        self.grants.lock().unwrap().push(FakeGrant {
            id: id.into(),
            tool: tool.into(),
            digest: args_digest(args),
            expires,
            revoked: false,
        });
    }

    fn revoke(&self, id: &str) {
        for g in self.grants.lock().unwrap().iter_mut() {
            if g.id == id {
                g.revoked = true;
            }
        }
    }
}

#[async_trait]
impl GrantCheck for FakeGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err("grant store unavailable".into());
        }
        if let Some(reason) = self.hard_refusal(call) {
            return Ok(GrantAnswer::Refused {
                kind: GrantRefusal::HardRefused,
                reason,
            });
        }
        let digest = args_digest(&call.arguments);
        let now = Utc::now();
        let found = self.grants.lock().unwrap().iter().find_map(|g| {
            (g.tool == call.tool && g.digest == digest && !g.revoked && g.expires > now)
                .then(|| g.id.clone())
        });
        match (found, call.attendance) {
            (Some(grant_id), _) => Ok(GrantAnswer::Allowed { grant_id }),
            (
                None,
                Attendance::Unattended {
                    approver_reachable: false,
                },
            ) => Ok(GrantAnswer::Refused {
                kind: GrantRefusal::NoApproverAvailable,
                reason: "unattended run".into(),
            }),
            (None, _) => Ok(GrantAnswer::NeedsHuman {
                reason: "no active grant covers this call".into(),
            }),
        }
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        let msg = call.arguments["msg"].as_str().unwrap_or("");
        msg.contains("format c:")
            .then(|| "formatting a drive is never allowed".to_string())
    }
}

const PROBE: &[&str] = &["test.probe"];

struct Setup {
    f: Fixture,
    grants: Arc<FakeGrants>,
    runs: Arc<AtomicUsize>,
    employee: EmployeeId,
}

async fn setup(risk: RiskLevel, effect: Effect) -> Setup {
    let mut f = Fixture::new().await;
    let (tool, runs) = probe("test.grant_probe", risk, effect);
    f.registry.register(tool).unwrap();
    Setup {
        f,
        grants: Arc::new(FakeGrants::default()),
        runs,
        employee: EmployeeId::new(),
    }
}

impl Setup {
    fn ctx(&self, policy: ApprovalPolicy) -> ToolContext {
        let grants: Arc<dyn GrantCheck> = self.grants.clone();
        let mut ctx = self.f.ctx(PROBE).with_policy(policy).with_grants(grants);
        ctx.employee_id = self.employee;
        ctx
    }
}

fn later() -> DateTime<Utc> {
    Utc::now() + Days::days(30)
}

#[tokio::test]
async fn matching_grant_runs_a_held_call_and_is_audited() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    let args = json!({"msg": "deploy notes"});
    s.grants.grant("g-1", "test.grant_probe", &args, later());

    let ctx = s.ctx(ApprovalPolicy::AskForHighRisk);
    let result = s.f.registry.invoke(&ctx, "test.grant_probe", args).await;
    assert_eq!(result.status, ToolStatus::Success, "{:?}", result.error);
    assert_eq!(s.runs.load(Ordering::SeqCst), 1);

    let row =
        s.f.registry
            .audit()
            .get(result.invocation_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(row.decision, AuditDecision::Allowed);
    assert_eq!(row.grant_id.as_deref(), Some("g-1"));
}

#[tokio::test]
async fn grant_for_other_arguments_does_not_apply() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    s.grants
        .grant("g-1", "test.grant_probe", &json!({"msg": "a"}), later());

    let ctx = s.ctx(ApprovalPolicy::AskForHighRisk);
    let result =
        s.f.registry
            .invoke(&ctx, "test.grant_probe", json!({"msg": "b"}))
            .await;
    assert_eq!(result.status, ToolStatus::ApprovalPending);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
    assert_eq!(
        result.data["grant_note"],
        "no active grant covers this call"
    );
    let row =
        s.f.registry
            .audit()
            .get(result.invocation_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(row.grant_id, None);
}

#[tokio::test]
async fn expired_grant_is_held_for_a_person() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    let args = json!({"msg": "old"});
    s.grants.grant(
        "g-old",
        "test.grant_probe",
        &args,
        Utc::now() - Days::days(1),
    );

    let ctx = s.ctx(ApprovalPolicy::AskForHighRisk);
    let result = s.f.registry.invoke(&ctx, "test.grant_probe", args).await;
    assert_eq!(result.status, ToolStatus::ApprovalPending);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn revoked_grant_stops_applying() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    let args = json!({"msg": "again"});
    s.grants.grant("g-2", "test.grant_probe", &args, later());
    let ctx = s.ctx(ApprovalPolicy::AskForHighRisk);

    let first =
        s.f.registry
            .invoke(&ctx, "test.grant_probe", args.clone())
            .await;
    assert_eq!(first.status, ToolStatus::Success);
    s.grants.revoke("g-2");
    let second = s.f.registry.invoke(&ctx, "test.grant_probe", args).await;
    assert_eq!(second.status, ToolStatus::ApprovalPending);
    assert_eq!(s.runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn hard_refusal_wins_even_when_policy_allows_everything() {
    let s = setup(RiskLevel::Low, Effect::Write).await;
    let ctx = s.ctx(ApprovalPolicy::AllowWithinLimits);
    let result =
        s.f.registry
            .invoke(&ctx, "test.grant_probe", json!({"msg": "format c:"}))
            .await;
    assert_eq!(result.status, ToolStatus::Denied);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
    assert!(result.error.unwrap().message.contains("never allowed"));
    let row =
        s.f.registry
            .audit()
            .get(result.invocation_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(row.decision, AuditDecision::DeniedPolicy);
    // Never offered for approval.
    assert!(
        s.f.registry
            .approvals()
            .list_pending(None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn approved_call_is_still_refused_when_hard_refused() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    let args = json!({"msg": "format c: please"});
    // Held without a grant check (e.g. created before grants were wired).
    let mut plain = s.f.ctx(PROBE).with_policy(ApprovalPolicy::AskForHighRisk);
    plain.employee_id = s.employee;
    let held = s.f.registry.invoke(&plain, "test.grant_probe", args).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    let id = held.approval_id.unwrap();
    s.f.registry
        .approvals()
        .approve(id, "owner", None)
        .await
        .unwrap();

    let ctx = s.ctx(ApprovalPolicy::AskForHighRisk);
    let result = s.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(result.status, ToolStatus::Denied);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
    let request = s.f.registry.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(
        request.status,
        ApprovalStatus::Approved,
        "approval left unused"
    );
}

#[tokio::test]
async fn emergency_stop_beats_a_grant_and_the_check_is_not_asked() {
    let s = setup(RiskLevel::Low, Effect::Read).await;
    let args = json!({"msg": "read"});
    s.grants.grant("g-3", "test.grant_probe", &args, later());
    let ctx = s.ctx(ApprovalPolicy::AllowWithinLimits);
    ctx.emergency_stop.store(true, Ordering::SeqCst);

    let result = s.f.registry.invoke(&ctx, "test.grant_probe", args).await;
    assert_eq!(result.status, ToolStatus::Denied);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
    assert_eq!(s.grants.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn grant_never_covers_critical_or_destructive_calls() {
    for (risk, id) in [
        (RiskLevel::Critical, "test.crit"),
        (RiskLevel::Medium, "test.delete"),
    ] {
        let mut f = Fixture::new().await;
        let (tool, runs) = probe(id, risk, Effect::Write);
        f.registry.register(tool).unwrap();
        let grants = Arc::new(FakeGrants::default());
        let args = json!({"msg": "x"});
        grants.grant("g-x", id, &args, later());
        let ctx = f
            .ctx(PROBE)
            .with_policy(ApprovalPolicy::AlwaysAsk)
            .with_grants(grants);
        let result = f.registry.invoke(&ctx, id, args).await;
        assert_eq!(result.status, ToolStatus::ApprovalPending, "{id}");
        assert_eq!(runs.load(Ordering::SeqCst), 0, "{id}");
    }
}

#[tokio::test]
async fn failed_check_never_runs_the_call() {
    let s = setup(RiskLevel::Medium, Effect::Write).await;
    s.grants.fail.store(true, Ordering::SeqCst);
    let allow = s.ctx(ApprovalPolicy::AllowWithinLimits);
    let refused =
        s.f.registry
            .invoke(&allow, "test.grant_probe", json!({"msg": "a"}))
            .await;
    assert_eq!(refused.status, ToolStatus::Denied);

    let ask = s.ctx(ApprovalPolicy::AlwaysAsk);
    let held =
        s.f.registry
            .invoke(&ask, "test.grant_probe", json!({"msg": "a"}))
            .await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unattended_run_without_approver_is_refused() {
    let s = setup(RiskLevel::High, Effect::Write).await;
    let ctx = s
        .ctx(ApprovalPolicy::AskForHighRisk)
        .with_attendance(Attendance::Unattended {
            approver_reachable: false,
        });
    let result =
        s.f.registry
            .invoke(&ctx, "test.grant_probe", json!({"msg": "a"}))
            .await;
    assert_eq!(result.status, ToolStatus::Denied);
    assert!(
        result
            .error
            .unwrap()
            .message
            .contains("nobody is available")
    );
    assert_eq!(s.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn builtin_tools_map_to_grant_actions() {
    let f = Fixture::new().await;
    for (id, action) in [
        ("fs.read", GrantAction::Read),
        ("fs.write", GrantAction::Write),
        ("fs.delete", GrantAction::Delete),
        ("http.fetch", GrantAction::Network),
        ("shell.run", GrantAction::Execute),
    ] {
        let d = f.registry.get(id).unwrap().descriptor();
        assert_eq!(GrantAction::for_tool(d), action, "{id}");
    }
}

/// Always wants a person, like an owner's "ask me first" rule.
struct AskFirst;

#[async_trait]
impl GrantCheck for AskFirst {
    async fn check(&self, _call: &GrantCall) -> Result<GrantAnswer, String> {
        Ok(GrantAnswer::MustAsk {
            reason: "asked first".into(),
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn must_ask_holds_a_call_the_policy_would_run() {
    let s = setup(RiskLevel::Low, Effect::Write).await;
    let args = json!({"msg": "x"});
    let plain = s.ctx(ApprovalPolicy::AskForHighRisk);
    let ran =
        s.f.registry
            .invoke(&plain, "test.grant_probe", args.clone())
            .await;
    assert_eq!(ran.status, ToolStatus::Success, "{:?}", ran.error);

    let asking = plain.with_grants(Arc::new(AskFirst));
    let held = s.f.registry.invoke(&asking, "test.grant_probe", args).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    assert_eq!(held.data["grant_note"], "asked first");
    assert_eq!(s.runs.load(Ordering::SeqCst), 1);
}
