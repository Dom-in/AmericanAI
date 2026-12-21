//! The gatekeeper tells the grant check when a granted call has run, so a
//! grant that stands for a one-time pre-approval can record its outcome. A
//! call that was held, refused or run without a grant is not reported.

mod common;

use aai_core::{ApprovalPolicy, RiskLevel};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, GrantAnswer, GrantCall, GrantCheck, ResourceLimits,
    Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput, ToolResult, ToolStatus,
};
use async_trait::async_trait;
use common::Fixture;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Echo(ToolDescriptor);

fn echo(risk: RiskLevel) -> Echo {
    Echo(ToolDescriptor {
        id: "test.finish_probe".into(),
        name: "finish probe".into(),
        description: "echo".into(),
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
        effect: Effect::Write,
        version: "0.0.1".into(),
    })
}

#[async_trait]
impl Tool for Echo {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }

    fn assess(&self, _ctx: &ToolContext, _args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(CallAssessment {
            risk: self.0.risk,
            extra_permissions: vec![],
            summary: "probe call".into(),
        })
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(format!(
            "echo {}",
            args["msg"].as_str().unwrap_or("")
        )))
    }
}

/// Grants exactly the message "granted" and records every finished call.
#[derive(Default)]
struct Recorder {
    finished: Mutex<Vec<(String, ToolStatus, String)>>,
}

#[async_trait]
impl GrantCheck for Recorder {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        Ok(if call.arguments["msg"] == "granted" {
            GrantAnswer::Allowed {
                grant_id: "pre-1".into(),
            }
        } else {
            GrantAnswer::NeedsHuman {
                reason: "no grant".into(),
            }
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }

    async fn call_finished(&self, grant_id: &str, result: &ToolResult) {
        self.finished.lock().unwrap().push((
            grant_id.to_string(),
            result.status,
            result.content.clone(),
        ));
    }
}

async fn setup(risk: RiskLevel) -> (Fixture, Arc<Recorder>) {
    let mut f = Fixture::new().await;
    f.registry.register(echo(risk)).unwrap();
    (f, Arc::new(Recorder::default()))
}

fn context(f: &Fixture, grants: &Arc<Recorder>, policy: ApprovalPolicy) -> ToolContext {
    let grants: Arc<dyn GrantCheck> = grants.clone();
    f.ctx(&["test.probe"])
        .with_policy(policy)
        .with_grants(grants)
}

#[tokio::test]
async fn a_granted_run_is_reported_once_with_its_result() {
    let (f, rec) = setup(RiskLevel::High).await;
    let ctx = context(&f, &rec, ApprovalPolicy::AskForHighRisk);
    let result = f
        .registry
        .invoke(&ctx, "test.finish_probe", json!({"msg": "granted"}))
        .await;
    assert_eq!(result.status, ToolStatus::Success, "{:?}", result.error);

    let finished = rec.finished.lock().unwrap().clone();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].0, "pre-1");
    assert_eq!(finished[0].1, ToolStatus::Success);
    assert!(finished[0].2.contains("echo granted"), "{finished:?}");
}

#[tokio::test]
async fn held_and_ungranted_calls_are_not_reported() {
    let (f, rec) = setup(RiskLevel::High).await;
    let ctx = context(&f, &rec, ApprovalPolicy::AskForHighRisk);
    let held = f
        .registry
        .invoke(&ctx, "test.finish_probe", json!({"msg": "other"}))
        .await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);

    // Low risk runs under the policy alone; no grant was used.
    let (f, rec2) = setup(RiskLevel::Low).await;
    let ctx = context(&f, &rec2, ApprovalPolicy::AskForHighRisk);
    let ran = f
        .registry
        .invoke(&ctx, "test.finish_probe", json!({"msg": "other"}))
        .await;
    assert_eq!(ran.status, ToolStatus::Success, "{:?}", ran.error);

    assert!(rec.finished.lock().unwrap().is_empty());
    assert!(rec2.finished.lock().unwrap().is_empty());
}

#[tokio::test]
async fn under_emergency_stop_a_grant_is_not_used_or_reported() {
    let (f, rec) = setup(RiskLevel::High).await;
    let ctx = context(&f, &rec, ApprovalPolicy::AskForHighRisk);
    ctx.emergency_stop
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let result = f
        .registry
        .invoke(&ctx, "test.finish_probe", json!({"msg": "granted"}))
        .await;
    assert_eq!(result.status, ToolStatus::Denied);
    assert!(rec.finished.lock().unwrap().is_empty());
}
