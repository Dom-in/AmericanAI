//! `plan.submit`: the employee hands in its plan for a person to approve.
//!
//! Every call is held for a person ([`Tool::requires_approval`]), whatever
//! the company's approval policy. Executing it is not enough on its own: the
//! tool runs only as the single execution of a person-approved request in
//! `tool_approvals` for this run (a standing grant that let the call run
//! directly is refused here), and only then marks the task's plan approved.
//! The owner's edit, when there is one, is what the employee is told to
//! follow.

use super::PlanState;
use super::store::{PlanStore, internal};
use aai_core::RiskLevel;
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, ResourceLimits, Tool, ToolContext, ToolDescriptor,
    ToolError, ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

/// Tool id of the plan submission.
pub const PLAN_SUBMIT: &str = "plan.submit";
/// Permission it needs: every employee with any grant holds it (baseline).
const PERMISSION: &str = "task.write";
const MAX_ITEMS: usize = 50;
const MAX_TEXT: usize = 2000;

pub struct PlanSubmitTool {
    descriptor: ToolDescriptor,
    store: PlanStore,
    state: PlanState,
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The plan as readable text, the same for the person deciding and for the
/// record of what was approved.
pub fn render_plan(args: &Value) -> String {
    let mut out = String::new();
    if let Some(s) = args.get("summary").and_then(Value::as_str) {
        out.push_str(s.trim());
        out.push_str("\n\n");
    }
    let section = |out: &mut String, title: &str, items: &[String], numbered: bool| {
        if items.is_empty() {
            return;
        }
        out.push_str(title);
        out.push('\n');
        for (i, item) in items.iter().enumerate() {
            if numbered {
                out.push_str(&format!("{}. {item}\n", i + 1));
            } else {
                out.push_str(&format!("- {item}\n"));
            }
        }
        out.push('\n');
    };
    section(&mut out, "Steps:", &strings(args, "steps"), true);
    section(
        &mut out,
        "Files and folders:",
        &strings(args, "files"),
        false,
    );
    section(&mut out, "Tools:", &strings(args, "tools"), false);
    if let Some(r) = args.get("risks").and_then(Value::as_str).map(str::trim)
        && !r.is_empty()
    {
        out.push_str("Risks: ");
        out.push_str(r);
        out.push('\n');
    }
    out.trim_end().to_string()
}

impl PlanSubmitTool {
    pub(crate) fn new(store: PlanStore, state: PlanState) -> Self {
        let list = |what: &str| json!({"type": "array", "maxItems": MAX_ITEMS, "items": {"type": "string", "maxLength": 500}, "description": what});
        Self {
            descriptor: ToolDescriptor {
                id: PLAN_SUBMIT.into(),
                name: "Submit plan for approval".into(),
                description: "Hand in your plan for this task. A person reviews it; until they approve it you may \
                              only read and investigate. Submit once you know the steps; if they ask for changes, \
                              revise and submit again."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "summary": {"type": "string", "maxLength": MAX_TEXT, "description": "What you will do and why, in a few sentences."},
                        "steps": list("The steps, in order."),
                        "files": list("Files and folders you expect to change."),
                        "tools": list("Tools you expect to use."),
                        "risks": {"type": "string", "maxLength": MAX_TEXT, "description": "What could go wrong, and how you will check."}
                    },
                    "required": ["summary", "steps"],
                    "additionalProperties": false
                }),
                output_description: "The approved plan to follow (the person may have edited it).".into(),
                permission: PERMISSION.into(),
                environment: ExecEnvironment::Workspace,
                timeout: Duration::from_secs(10),
                limits: ResourceLimits {
                    max_output_bytes: 32 * 1024,
                    max_input_bytes: 32 * 1024,
                },
                risk: RiskLevel::High,
                effect: Effect::Write,
                version: "1.0.0".into(),
            },
            store,
            state,
        }
    }
}

#[async_trait]
impl Tool for PlanSubmitTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        if ctx.task_id.is_none() {
            return Err(ToolError::InvalidArguments(
                "a plan can only be submitted for a task".into(),
            ));
        }
        let summary = args.get("summary").and_then(Value::as_str).unwrap_or("");
        let short: String = summary.chars().take(160).collect();
        Ok(CallAssessment {
            risk: RiskLevel::High,
            extra_permissions: Vec::new(),
            summary: format!("Plan for approval: {}", short.replace('\n', " ")),
        })
    }

    fn requires_approval(&self, _ctx: &ToolContext, _args: &Value) -> bool {
        true
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let task = ctx.task_id.ok_or_else(|| {
            ToolError::InvalidArguments("a plan can only be submitted for a task".into())
        })?;
        // The single execution of a person-approved request for this run.
        let approval: Option<String> = sqlx::query_scalar(
            "SELECT id FROM tool_approvals WHERE run_id = ? AND tool = ? AND status = 'executed'
               AND outcome IS NULL AND decided_by IS NOT NULL ORDER BY executed_at DESC LIMIT 1",
        )
        .bind(ctx.run_id.to_string())
        .bind(PLAN_SUBMIT)
        .fetch_optional(self.store.pool())
        .await
        .map_err(|e| ToolError::Execution(internal(e).to_string()))?;
        let Some(approval) = approval else {
            return Err(ToolError::PolicyDenied(
                "a plan counts only when a person approves it; it was not approved".into(),
            ));
        };
        let submitted = render_plan(&args);
        let edited = self
            .store
            .mark_approved(&approval, task, ctx.run_id, &submitted)
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        self.state.set_approved(task);
        Ok(ToolOutput::text(match edited {
            Some(text) => format!(
                "Your plan was approved with changes by the person who reviewed it. Follow this version:\n\n{text}"
            ),
            None => format!("Your plan was approved. Follow it:\n\n{submitted}"),
        }))
    }
}
