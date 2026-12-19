//! The boss's tools for its hires' models (aai-staffing boss set-up).
//!
//! * `staffing.hire_model_options` (read): every connected model with
//!   whether the hire may use it and why not, and a proposed chain to start
//!   from.
//! * `staffing.set_up_hire_models` (write): the boss proposes a model and
//!   fallback chain for one hire. Code decides: aai-staffing loads boss and
//!   hire from the database (the boss is always the running employee, never
//!   a person), checks the boss's authority, the chain against the staffing
//!   rules and the company's "boss sets up models" setting. With "ask me"
//!   (the default) the proposal waits for the owner; "within the rules"
//!   applies it and records it; "off" refuses.
//!
//! Both need `task.propose`, the grant bosses already hold to propose work.

use super::pool::pool_of;
use super::reviews::review_stats_of;
use aai_core::RiskLevel;
use aai_core::id::EmployeeId;
use aai_gateway::Gateway;
use aai_models::CatalogStore;
use aai_security::Actor;
use aai_staffing::{BossAssignment, Chain, ProposalPrefs, StaffingService};
use aai_storage::Db;
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, ResourceLimits, Tool, ToolContext, ToolDescriptor,
    ToolError, ToolOutput, ToolRegistry,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

pub const OPTIONS_TOOL: &str = "staffing.hire_model_options";
pub const SET_UP_TOOL: &str = "staffing.set_up_hire_models";
/// The grant bosses use to propose work (`aai_toolkit` `task.propose`).
pub const PERMISSION: &str = "task.propose";

fn describe(
    id: &str,
    name: &str,
    description: &str,
    schema: Value,
    effect: Effect,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.into(),
        name: name.into(),
        description: description.into(),
        input_schema: schema,
        output_description: "JSON: the result and, when refused, the reasons.".into(),
        permission: PERMISSION.into(),
        environment: ExecEnvironment::Workspace,
        timeout: Duration::from_secs(30),
        limits: ResourceLimits {
            max_output_bytes: 64 * 1024,
            max_input_bytes: 64 * 1024,
        },
        risk: match effect {
            Effect::Read => RiskLevel::Low,
            _ => RiskLevel::Medium,
        },
        effect,
        version: "1.0.0".into(),
    }
}

fn hire_id(args: &Value) -> Result<EmployeeId, ToolError> {
    args.get("hire_id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ToolError::InvalidArguments("hire_id must be an employee id".into()))
}

fn failed(e: impl std::fmt::Display) -> ToolError {
    ToolError::Execution(e.to_string())
}

#[derive(Clone)]
struct Sources {
    db: Db,
    gateway: Gateway,
    staffing: StaffingService,
    catalog: CatalogStore,
}

struct HireOptions {
    d: ToolDescriptor,
    src: Sources,
}

#[async_trait]
impl Tool for HireOptions {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let hire = hire_id(&args)?;
        let pool = pool_of(&self.src.gateway, &self.src.staffing, &self.src.catalog)
            .await
            .map_err(failed)?;
        let models = self
            .src
            .staffing
            .eligibility_for(hire, &pool)
            .await
            .map_err(failed)?;
        let stats = review_stats_of(&self.src.db, &self.src.gateway)
            .await
            .map_err(failed)?;
        let proposal = self
            .src
            .staffing
            .propose_chain(hire, &pool, &stats, &ProposalPrefs::default())
            .await
            .map_err(failed)?;
        let data = json!({ "models": models, "proposed_chain": proposal.to_chain(), "reasons": proposal.reasons });
        Ok(ToolOutput::text(data.to_string()).with_data(data))
    }
}

struct SetUpHire {
    d: ToolDescriptor,
    src: Sources,
}

#[async_trait]
impl Tool for SetUpHire {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(CallAssessment {
            risk: self.d.risk,
            extra_permissions: Vec::new(),
            summary: format!("propose models and fallbacks for hire {}", hire_id(args)?),
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let hire = hire_id(&args)?;
        let chain: Chain = serde_json::from_value(args.get("chain").cloned().unwrap_or_default())
            .map_err(|e| ToolError::InvalidArguments(format!("chain: {e}")))?;
        let reason = args
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let pool = pool_of(&self.src.gateway, &self.src.staffing, &self.src.catalog)
            .await
            .map_err(failed)?;
        let boss = ctx.employee_id;
        let outcome = self
            .src
            .staffing
            .submit_boss_assignment(
                &Actor::Employee(boss),
                boss,
                &BossAssignment {
                    hire_id: hire,
                    chain: Chain {
                        employee_id: hire,
                        ..chain
                    },
                    reason,
                },
                &pool,
            )
            .await
            .map_err(failed)?;
        let data = serde_json::to_value(&outcome).map_err(failed)?;
        Ok(ToolOutput::text(data.to_string()).with_data(data))
    }
}

/// Register the boss's two staffing tools.
pub fn register_boss_tools(
    registry: &mut ToolRegistry,
    db: &Db,
    gateway: &Gateway,
    staffing: &StaffingService,
) -> Result<(), ToolError> {
    let src = Sources {
        db: db.clone(),
        gateway: gateway.clone(),
        staffing: staffing.clone(),
        catalog: CatalogStore::new(db.pool().clone()),
    };
    let hire = json!({ "type": "string", "minLength": 1, "maxLength": 64 });
    registry.register(HireOptions {
        d: describe(
            OPTIONS_TOOL,
            "Hire model options",
            "List the connected models one of your hires may run on, with the reason a model is not allowed, and a proposed fallback chain to start from.",
            json!({ "type": "object", "properties": { "hire_id": hire }, "required": ["hire_id"], "additionalProperties": false }),
            Effect::Read,
        ),
        src: src.clone(),
    })?;
    registry.register(SetUpHire {
        d: describe(
            SET_UP_TOOL,
            "Set up a hire's models",
            "Propose the model and fallback chain for one of your hires. The chain's first try block is the hire's model; use the chain format from staffing.hire_model_options. The app checks it against the staffing rules; depending on the company setting it waits for the owner, is applied, or is refused. Explain your choice in reason.",
            json!({
                "type": "object",
                "properties": {
                    "hire_id": hire,
                    "chain": { "type": "object" },
                    "reason": { "type": "string", "minLength": 1, "maxLength": 2000 }
                },
                "required": ["hire_id", "chain", "reason"],
                "additionalProperties": false
            }),
            Effect::Write,
        ),
        src,
    })?;
    Ok(())
}
