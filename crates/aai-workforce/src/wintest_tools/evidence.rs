//! `test.record_evidence`.

use super::util::{blocking, descriptor, lock, opt_str, str_arg, task_error, wt_error};
use super::{Captured, TEST_EVIDENCE, WintestToolset};
use aai_core::RiskLevel;
use aai_tasks::{Actor, CompletionReport, LinkKind, NewLink, Task, TaskResult};
use aai_tools::{Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

// ---- test.record_evidence ---------------------------------------------------------------

pub(super) struct TestRecordEvidence {
    descriptor: ToolDescriptor,
    set: WintestToolset,
}

impl TestRecordEvidence {
    pub(super) fn new(set: WintestToolset) -> Self {
        let descriptor = descriptor(
            "test.record_evidence",
            "Attach test evidence",
            "Attach screenshots you captured in this run (app.screenshot) to the task you are working on, with what \
             you tested and what you observed. The files are linked to the task and your description is added to its \
             completion report as YOUR CLAIM, marked not verified: it does not verify acceptance criteria or complete \
             the task - a reviewer decides that. Only the task assigned to you can be given evidence.",
            json!({
                "type": "object",
                "required": ["description", "evidence_ids"],
                "additionalProperties": false,
                "properties": {
                    "description": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "What you did and what you saw."},
                    "evidence_ids": {"type": "array", "minItems": 1, "maxItems": 20, "items": {"type": "string", "maxLength": 64}},
                    "outcome": {"type": "string", "enum": ["pass", "fail", "observation"], "description": "What you observed against the expectation."},
                    "criterion_index": {"type": "integer", "minimum": 0, "maximum": 99, "description": "The acceptance criterion this speaks to (#n in task.get)."}
                }
            }),
            "Confirmation, with the files linked and the claim recorded.",
            TEST_EVIDENCE,
            Duration::from_secs(30),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor, set }
    }
}

fn own_task(ctx: &ToolContext, task: &Task) -> Result<(), ToolError> {
    if ctx.company_id.is_some_and(|c| c != task.company) {
        return Err(ToolError::NotFound {
            entity: "task",
            id: task.id.to_string(),
        });
    }
    if task.assignee != Some(ctx.employee_id) {
        return Err(ToolError::PolicyDenied(format!(
            "task {} is not assigned to you; evidence can only be attached to your own task",
            task.id
        )));
    }
    Ok(())
}

#[async_trait]
impl Tool for TestRecordEvidence {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let Some(tasks) = self.set.inner.tasks.clone() else {
            return Err(ToolError::Execution("task service unavailable".into()));
        };
        let task_id = ctx.task_id.ok_or_else(|| {
            ToolError::PolicyDenied(
                "this run is not working on a task, so there is nothing to attach evidence to"
                    .into(),
            )
        })?;
        let tasks = tasks.acting_as(Actor::Employee(ctx.employee_id));
        let task = tasks.get_task(task_id).await.map_err(task_error)?;
        own_task(ctx, &task)?;
        let criteria = task.spec.acceptance_criteria.len();
        let criterion = args
            .get("criterion_index")
            .and_then(Value::as_u64)
            .map(|i| i as usize);
        if let Some(i) = criterion
            && i >= criteria
        {
            return Err(ToolError::InvalidArguments(format!(
                "criterion #{i} does not exist; the task has {criteria}"
            )));
        }
        let ids: Vec<String> = args
            .get("evidence_ids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let captured: Vec<Captured> = {
            let runs = lock(&self.set.inner.runs);
            let state = runs.get(&ctx.run_id);
            ids.iter()
                .map(|id| {
                    state
                        .and_then(|s| s.evidence.get(id))
                        .cloned()
                        .ok_or_else(|| ToolError::NotFound {
                            entity: "screenshot captured by this run",
                            id: id.clone(),
                        })
                })
                .collect::<Result<_, _>>()?
        };
        // The files must still be exactly what was captured.
        let check = captured.clone();
        blocking(move || {
            for c in &check {
                let (sha, size) = aai_wintest::evidence::sha256_file(&c.path).map_err(wt_error)?;
                if sha != c.sha256 || size != c.size_bytes {
                    return Err(ToolError::PolicyDenied(format!(
                        "evidence {} was changed after it was captured; it cannot be attached",
                        c.id
                    )));
                }
            }
            Ok(())
        })
        .await?;

        for c in &captured {
            let label: String = c.label.chars().take(60).collect();
            tasks
                .add_link(
                    task.id,
                    NewLink {
                        kind: LinkKind::File,
                        reference: c.path.display().to_string(),
                        title: format!(
                            "Test screenshot {} ({label}; {} sha256 {}) - employee claim, not verified",
                            c.id,
                            c.app_id,
                            &c.sha256[..16.min(c.sha256.len())]
                        ),
                    },
                )
                .await
                .map_err(task_error)?;
        }

        let mut line = String::new();
        if let Some(i) = criterion {
            line.push_str(&format!("[criterion #{i}] "));
        }
        let outcome = opt_str(&args, "outcome").unwrap_or("observation");
        line.push_str(&format!("(test, observed: {outcome}) "));
        line.push_str(str_arg(&args, "description")?.trim());
        line.push_str(" -- evidence: ");
        line.push_str(
            &captured
                .iter()
                .map(|c| format!("{} {} sha256 {}", c.id, c.path.display(), c.sha256))
                .collect::<Vec<_>>()
                .join("; "),
        );
        line.push_str(" [claimed by employee, not verified]");

        // Only the completion report changes. Evidence entries (what
        // verification counts), test results and deliverables are left exactly
        // as stored: the task engine keeps stored values for fields sent empty.
        let previous = task.result.clone().unwrap_or_default();
        let mut report = previous.completion_report.clone().unwrap_or_default();
        report.how_verified.push(line.clone());
        let result = TaskResult {
            completion_report: Some(CompletionReport {
                summary: report.summary,
                what_changed: report.what_changed,
                how_verified: report.how_verified,
                follow_ups: report.follow_ups,
            }),
            ..TaskResult::default()
        };
        let updated = tasks
            .record_result(task.id, result)
            .await
            .map_err(task_error)?;
        let unverified =
            aai_tasks::verification::unverified_criteria(&updated.spec, updated.result.as_ref());
        Ok(ToolOutput::text(format!(
            "Attached {} screenshot(s) to task {} and recorded your claim (not verified; a reviewer decides). \
             {} acceptance criteri{} still awaiting verification.",
            captured.len(),
            updated.id,
            unverified.len(),
            if unverified.len() == 1 { "on" } else { "a" }
        ))
        .with_data(json!({
            "task_id": updated.id,
            "evidence_ids": ids,
            "claim": line,
            "verified": false,
        })))
    }
}
