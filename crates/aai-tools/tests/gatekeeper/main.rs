//! The gatekeeper's guarantees: permission, validation, approval, emergency
//! stop, timeout, panic isolation, truncation and audit, all enforced in code.

#[path = "../common/mod.rs"]
mod common;

mod approvals;
mod network;
mod orders;
mod outgoing;
mod registration;
mod runtime;
mod safety;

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
