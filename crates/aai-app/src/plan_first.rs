//! Plan, then approve, then execute: the owner's side.
//!
//! The option (per company, employee or task) and the owner's edit of a held
//! plan are changes only a verified person may make; both are authorised and
//! put on the audit trail before they are stored. Approving a plan and
//! requesting changes go through the normal approval commands
//! (`approve_tool_call`, `reject_tool_call` with a note): a plan is a held
//! `plan.submit` call. See `aai-workforce/src/plan_gate.rs`.

use crate::AppCore;
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_tools::{ApprovalId, ApprovalStatus};
use aai_workforce::{PLAN_SUBMIT, plan_required};
pub use aai_workforce::{PlanFirstMode, PlanScope, TaskPlanRecord};
use serde::Serialize;
use serde_json::json;

/// Longest plan the owner may store as an edit.
const MAX_EDIT_CHARS: usize = 20_000;

/// What the task screen shows about plan-first for one task.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskPlanFirst {
    /// The option set on this task itself, if any.
    pub task_mode: Option<PlanFirstMode>,
    /// The option in force (task, then employee, then company).
    pub effective: PlanFirstMode,
    /// Whether the task needs an approved plan before work.
    pub required: bool,
    /// Whether a person has approved a plan for it.
    pub approved: bool,
    /// Plans edited or approved so far, oldest first.
    pub plans: Vec<TaskPlanRecord>,
}

fn human(actor: &Actor, what: &str) -> CoreResult<String> {
    actor
        .human()
        .map(|h| format!("user:{}", h.user_id()))
        .ok_or_else(|| CoreError::PermissionDenied(format!("only a signed-in person can {what}")))
}

impl AppCore {
    async fn plan_resource(&self, scope: PlanScope) -> CoreResult<Resource> {
        Ok(match scope {
            PlanScope::Company(c) => {
                self.org.get_company(c).await?;
                Resource::Company(c)
            }
            PlanScope::Employee(e) => Resource::Employee {
                company: self.org.get_employee(e).await?.company_id,
                employee: Some(e),
            },
            PlanScope::Task(t) => Resource::Task {
                company: self.tasks.get_task(t).await?.company,
                task: Some(t),
            },
        })
    }

    /// The plan-first option set exactly at `scope`.
    pub async fn plan_first_mode(&self, scope: PlanScope) -> CoreResult<Option<PlanFirstMode>> {
        self.plan_first.store().mode_at(scope).await
    }

    /// Set (`None`: remove, so the wider option applies) the plan-first
    /// option at `scope`. A verified person with `policy.change` only; audited.
    pub async fn set_plan_first_mode(
        &self,
        actor: &Actor,
        scope: PlanScope,
        mode: Option<PlanFirstMode>,
    ) -> CoreResult<()> {
        let who = human(actor, "change when plans need approval")?;
        let resource = self.plan_resource(scope).await?;
        let before = self.plan_first.store().mode_at(scope).await?;
        self.security
            .require_and_record(
                actor,
                Action::PolicyChange,
                &resource,
                json!({"plan_first": scope, "before": before, "after": mode}),
            )
            .await?;
        self.plan_first.store().set_mode(scope, mode, &who).await
    }

    /// Plan-first for one task: the option in force and its plans.
    pub async fn task_plan_first(&self, task: TaskId) -> CoreResult<TaskPlanFirst> {
        let t = self.tasks.get_task(task).await?;
        let effective = self.plan_first.mode_for(&t).await?;
        let store = self.plan_first.store();
        Ok(TaskPlanFirst {
            task_mode: store.mode_at(PlanScope::Task(task)).await?,
            effective,
            required: plan_required(effective, &t),
            approved: store.has_approved_plan(task).await?,
            plans: store.for_task(task).await?,
        })
    }

    /// Store the owner's edited version of a held plan; approving it then
    /// hands the employee this version. Only while the plan is undecided; a
    /// verified person allowed to approve it only; audited.
    pub async fn edit_task_plan(
        &self,
        actor: &Actor,
        id: ApprovalId,
        text: String,
    ) -> CoreResult<()> {
        let who = human(actor, "edit a plan")?;
        let text = text.trim().to_string();
        if text.is_empty() || text.chars().count() > MAX_EDIT_CHARS {
            return Err(CoreError::Invalid(format!(
                "an edited plan must have between 1 and {MAX_EDIT_CHARS} characters"
            )));
        }
        let request = self
            .tools
            .approvals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("approval request", id.to_string()))?;
        if request.tool != PLAN_SUBMIT {
            return Err(CoreError::Invalid("this request is not a plan".into()));
        }
        if request.status != ApprovalStatus::Pending {
            return Err(CoreError::Conflict(
                "this plan was already decided; it can no longer be edited".into(),
            ));
        }
        let task = request
            .task_id
            .ok_or_else(|| CoreError::Invalid("this plan has no task".into()))?;
        self.security
            .require_and_record(
                actor,
                Action::approve(request.risk),
                &Resource::Approval {
                    company: request.company_id,
                    id: Some(id.to_string()),
                },
                json!({"plan_edited": id.to_string(), "task": task.to_string(), "chars": text.chars().count()}),
            )
            .await?;
        self.plan_first
            .store()
            .save_edit(&id.to_string(), task, request.run_id, &text, &who)
            .await
    }
}
