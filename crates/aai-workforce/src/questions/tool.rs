//! `owner.ask`: the employee asks the owner to choose.
//!
//! Running the tool only stores the question; [`super::QuestionTools`] makes
//! the run wait for the answer. Who asks, and for which task and company,
//! comes from the run, never from the arguments.

use super::store::{NewQuestion, QuestionChoice, QuestionStore};
use aai_core::{CoreError, RiskLevel};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, ResourceLimits, Tool, ToolContext, ToolDescriptor,
    ToolError, ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

/// Tool id of the question.
pub const OWNER_ASK: &str = "owner.ask";
/// Every employee with any grant holds it (baseline), like `plan.submit`.
const PERMISSION: &str = "task.write";

pub struct AskOwnerTool {
    descriptor: ToolDescriptor,
    store: QuestionStore,
}

impl AskOwnerTool {
    pub fn new(store: QuestionStore) -> Self {
        Self {
            descriptor: ToolDescriptor {
                id: OWNER_ASK.into(),
                name: "Ask the owner".into(),
                description: "Ask the owner one question when the work cannot go on well without their choice: which of \
                              several directions they want, or a fact only they know. Give 2 to 5 choices, say which \
                              one you recommend and why, in plain words. You stop until they answer, which may take \
                              hours, so first do everything that does not depend on it, and decide small things \
                              yourself. This is not a way to get permission: the answer approves no action. Never \
                              ask for passwords or keys."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "question": {"type": "string", "minLength": 5, "maxLength": 500, "description": "The question, in one or two plain sentences."},
                        "details": {"type": "string", "maxLength": 2000, "description": "What the owner needs to know to choose, if the question is not enough."},
                        "choices": {
                            "type": "array", "minItems": 2, "maxItems": 5,
                            "description": "The possible answers. The owner can also answer in their own words.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "label": {"type": "string", "minLength": 1, "maxLength": 120, "description": "The answer, in a few words."},
                                    "detail": {"type": "string", "maxLength": 300, "description": "What choosing it means."}
                                },
                                "required": ["label"],
                                "additionalProperties": false
                            }
                        },
                        "recommended": {"type": "integer", "minimum": 1, "maximum": 5, "description": "Number of the choice you recommend; the first is 1."},
                        "reason": {"type": "string", "minLength": 3, "maxLength": 500, "description": "Why you recommend it, in one sentence."}
                    },
                    "required": ["question", "choices", "recommended", "reason"],
                    "additionalProperties": false
                }),
                output_description: "The owner's answer.".into(),
                permission: PERMISSION.into(),
                environment: ExecEnvironment::Workspace,
                timeout: Duration::from_secs(10),
                limits: ResourceLimits {
                    max_output_bytes: 16 * 1024,
                    max_input_bytes: 16 * 1024,
                },
                risk: RiskLevel::Low,
                // It changes nothing the employee works on, and asking the
                // same thing again returns the question already open, so it is
                // safe to repeat after an interruption. Asking is also allowed
                // while a task still needs an approved plan.
                effect: Effect::Read,
                version: "1.0.0".into(),
            },
            store,
        }
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse(ctx: &ToolContext, args: &Value) -> Result<NewQuestion, ToolError> {
    let bad = |m: &str| ToolError::InvalidArguments(m.into());
    let (Some(task_id), Some(company_id)) = (ctx.task_id, ctx.company_id) else {
        return Err(bad("a question can only be asked while working on a task"));
    };
    let choices = args
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("choices are missing"))?
        .iter()
        .map(|c| {
            Ok(QuestionChoice {
                label: text(c, "label").ok_or_else(|| bad("a choice has no label"))?,
                detail: text(c, "detail"),
            })
        })
        .collect::<Result<Vec<_>, ToolError>>()?;
    let recommended = args
        .get("recommended")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|n| n.checked_sub(1))
        .ok_or_else(|| bad("say which choice you recommend, counting from 1"))?;
    let new = NewQuestion {
        company_id,
        employee_id: ctx.employee_id,
        task_id,
        run_id: ctx.run_id,
        question: text(args, "question").ok_or_else(|| bad("the question is empty"))?,
        details: text(args, "details"),
        choices,
        recommended,
        recommended_reason: text(args, "reason")
            .ok_or_else(|| bad("say why you recommend that choice"))?,
    };
    new.check().map_err(|m| bad(&m))?;
    Ok(new)
}

#[async_trait]
impl Tool for AskOwnerTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let q = parse(ctx, args)?;
        Ok(CallAssessment {
            risk: RiskLevel::Low,
            extra_permissions: Vec::new(),
            summary: format!("Question for the owner: {}", q.question.replace('\n', " ")),
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let q = self
            .store
            .ask(parse(ctx, &args)?)
            .await
            .map_err(|e| match e {
                CoreError::Conflict(m) | CoreError::Invalid(m) => ToolError::InvalidArguments(m),
                e => ToolError::Execution(e.to_string()),
            })?;
        Ok(ToolOutput::text(format!(
            "The owner was asked: {}",
            q.question
        )))
    }
}
