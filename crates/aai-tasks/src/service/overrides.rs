//! Authorised dependency overrides.

use super::tasks::{task_payload, with as merge};
use super::{TaskService, required_text};
use crate::actor::Actor;
use crate::error::TaskError;
use crate::links::DependencyOverride;
use crate::status::TaskStatus;
use aai_core::EventKind;
use aai_core::id::TaskId;
use serde_json::json;

impl TaskService {
    /// Let `task` start although its dependency `depends_on` is not complete.
    ///
    /// Allowed only for [`Actor::Owner`], or for an actor the injected
    /// [`crate::AuthorityView`] approves (`with_authority`); without a view
    /// nobody but the owner has the authority. A justification is mandatory.
    ///
    /// The override lifts exactly one thing: this edge no longer gates the
    /// task's entry into Ready/Assigned/InProgress, so the readiness rule
    /// treats it as satisfied (a task held back only by it becomes Ready).
    /// The edge stays in the graph; cycle checks, evidence, subtask and every
    /// other gate are untouched, and the dependency itself is not altered.
    /// The decision is stored (who, why, when), published and shown in
    /// `task_detail`. Removing the dependency removes the override.
    pub async fn override_dependency(
        &self,
        task: TaskId,
        depends_on: TaskId,
        actor: Actor,
        justification: impl Into<String>,
    ) -> Result<DependencyOverride, TaskError> {
        let svc = self.acting_as(actor);
        let _guard = svc.lock().await;
        let t = svc.require_task(task).await?;
        let d = svc.require_task(depends_on).await?;
        if !svc
            .deps()
            .dependencies_of(task)
            .await?
            .contains(&depends_on)
        {
            return Err(TaskError::not_found(
                "dependency",
                format!("{task} -> {depends_on}"),
            ));
        }
        if t.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {}; its dependencies are frozen",
                t.title, t.status
            )));
        }
        if d.status == TaskStatus::Completed {
            return Err(TaskError::invalid(format!(
                "dependency \"{}\" is already completed: there is nothing to override",
                d.title
            )));
        }
        let justification = required_text("override justification", &justification.into())?;
        let authorised = match actor {
            Actor::Owner => true,
            other => match svc.authority() {
                Some(view) => view
                    .may_override_dependencies(other, task)
                    .await
                    .map_err(|e| TaskError::Authority(e.to_string()))?,
                None => false,
            },
        };
        if !authorised {
            return Err(TaskError::NotAuthorised(format!(
                "{actor} may not override the dependencies of task \"{}\"",
                t.title
            )));
        }
        let record = DependencyOverride {
            task,
            depends_on,
            actor,
            justification,
            created_at: svc.now(),
        };
        svc.links().upsert_override(&record).await?;
        svc.publish(
            EventKind::TaskUpdated,
            format!(
                "Dependency of \"{}\" on \"{}\" ({}) overridden by {actor}: {}",
                t.title, d.title, d.status, record.justification
            ),
            merge(
                task_payload(&t),
                json!({"change": "dependency_overridden", "depends_on_id": depends_on,
                       "dependency_status": d.status, "justification": record.justification}),
            ),
        );
        svc.reevaluate(task).await?;
        Ok(record)
    }

    /// Withdraw an override. Anyone may: it only restores the rule. A task
    /// that has not started is re-checked (it may fall back to Planned or
    /// Blocked); work already started is left alone.
    pub async fn revoke_dependency_override(
        &self,
        task: TaskId,
        depends_on: TaskId,
        actor: Actor,
    ) -> Result<(), TaskError> {
        let svc = self.acting_as(actor);
        let _guard = svc.lock().await;
        let t = svc.require_task(task).await?;
        if !svc.links().delete_override(task, depends_on).await? {
            return Err(TaskError::not_found(
                "dependency override",
                format!("{task} -> {depends_on}"),
            ));
        }
        svc.publish(
            EventKind::TaskUpdated,
            format!("Dependency override on \"{}\" revoked by {actor}", t.title),
            merge(
                task_payload(&t),
                json!({"change": "dependency_override_revoked", "depends_on_id": depends_on}),
            ),
        );
        svc.reevaluate(task).await?;
        Ok(())
    }

    /// The overrides recorded on a task's dependencies.
    pub async fn list_dependency_overrides(
        &self,
        task: TaskId,
    ) -> Result<Vec<DependencyOverride>, TaskError> {
        self.require_task(task).await?;
        Ok(self.links().overrides_of(task).await?)
    }
}
