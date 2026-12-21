//! Run-time hooks around every employee run (v0.1.1 wiring).
//!
//! - [`FallbackModels`] (a `ModelClient`): picks each run's model with the
//!   router's per-employee fallback (`Router::choose_for_employee`) and
//!   reports every provider outcome to the router's circuit breakers. The
//!   budget gate (`aai_workforce::BudgetedModels`) wraps it.
//! - [`ContextDirectory`] (an `EmployeeDirectory`): stamps the employee id
//!   into the run's model policy, so model selection knows whose run it is.

mod models;

pub use models::{FallbackModels, to_chain};

use aai_automation::WorkflowId;
use aai_core::CoreResult;
use aai_core::id::{EmployeeId, TaskId};
use aai_tasks::{Task, TaskService};
use aai_workforce::{EmployeeDirectory, WorkerProfile};
use async_trait::async_trait;
use std::sync::Arc;

/// Key under which [`ContextDirectory`] puts the run's identity into
/// `ModelNeeds::policy`. `AgentModelPolicy` ignores unknown keys.
pub const RUN_CONTEXT_KEY: &str = "run_context";

/// The employee a run's model policy was stamped with, if any (runs started
/// before this wiring have none and use the plain router ranking).
pub fn policy_employee(policy: &serde_json::Value) -> Option<EmployeeId> {
    policy
        .get(RUN_CONTEXT_KEY)?
        .get("employee_id")?
        .as_str()?
        .parse()
        .ok()
}

/// The automation whose task the run works on, if any.
pub fn policy_automation(policy: &serde_json::Value) -> Option<WorkflowId> {
    policy
        .get(RUN_CONTEXT_KEY)?
        .get("automation_id")?
        .as_str()?
        .parse()
        .ok()
}

/// Wraps the organisation directory and stamps each profile's model policy
/// with the employee id (see [`RUN_CONTEXT_KEY`]), and with the automation that
/// created the task, so its own model can be used.
pub struct ContextDirectory {
    inner: Arc<dyn EmployeeDirectory>,
    tasks: Option<TaskService>,
}

impl ContextDirectory {
    pub fn new(inner: Arc<dyn EmployeeDirectory>) -> Self {
        Self { inner, tasks: None }
    }

    /// Look up which automation created a task.
    pub fn with_tasks(mut self, tasks: TaskService) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// From the origin the task service itself recorded when the task was
    /// created; nothing a person or a model can write.
    async fn automation_of(&self, task: TaskId) -> CoreResult<Option<WorkflowId>> {
        let Some(tasks) = &self.tasks else {
            return Ok(None);
        };
        let history = tasks.status_history_with_origin(task).await?;
        Ok(history
            .first()
            .and_then(|h| h.origin.as_ref())
            .and_then(|o| o.to_string().strip_prefix("automation:")?.parse().ok()))
    }
}

#[async_trait]
impl EmployeeDirectory for ContextDirectory {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
        let Some(mut profile) = self.inner.profile(employee).await? else {
            return Ok(None);
        };
        let context = serde_json::json!({ "employee_id": employee.to_string() });
        match &mut profile.model_policy {
            serde_json::Value::Object(map) => {
                map.insert(RUN_CONTEXT_KEY.into(), context);
            }
            serde_json::Value::Null => {
                profile.model_policy = serde_json::json!({ RUN_CONTEXT_KEY: context });
            }
            // Not an object: leave it as it is; the policy parser reports it.
            _ => {}
        }
        Ok(Some(profile))
    }

    async fn profile_for_task(
        &self,
        employee: EmployeeId,
        task: &Task,
    ) -> CoreResult<Option<WorkerProfile>> {
        let Some(mut profile) = self.profile(employee).await? else {
            return Ok(None);
        };
        if let Some(automation) = self.automation_of(task.id).await?
            && let Some(context) = profile.model_policy.get_mut(RUN_CONTEXT_KEY)
        {
            context["automation_id"] = serde_json::json!(automation.to_string());
        }
        Ok(Some(profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(WorkerProfile);

    #[async_trait]
    impl EmployeeDirectory for One {
        async fn profile(&self, _: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
            Ok(Some(self.0.clone()))
        }
    }

    fn profile(policy: serde_json::Value) -> WorkerProfile {
        WorkerProfile {
            employee_id: EmployeeId::new(),
            name: "Ada".into(),
            title: "Developer".into(),
            instructions: String::new(),
            model_policy: policy,
            uses_tools: false,
            needs_vision: false,
        }
    }

    #[tokio::test]
    async fn the_policy_carries_the_employee_and_keeps_its_settings() {
        let id = EmployeeId::new();
        for policy in [
            serde_json::Value::Null,
            serde_json::json!({ "only_listed": true }),
        ] {
            let dir = ContextDirectory::new(Arc::new(One(profile(policy.clone()))));
            let p = dir.profile(id).await.unwrap().unwrap();
            assert_eq!(policy_employee(&p.model_policy), Some(id));
            let parsed: aai_workforce::AgentModelPolicy =
                serde_json::from_value(p.model_policy).unwrap();
            assert_eq!(parsed.only_listed, !policy.is_null());
        }
        assert_eq!(policy_employee(&serde_json::Value::Null), None);
    }
}
