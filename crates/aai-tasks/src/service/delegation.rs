//! Runaway protection for delegation: a cap on how many times a task can be
//! passed from one assignee to another.
//!
//! Managers hand work on; a confused one can hand the same task round in
//! circles forever. Each time [`TaskService::assign`] gives a task to someone
//! other than its last assignee, it counts as a re-delegation. Once a task
//! has been re-delegated as many times as its company allows, the next
//! attempt is refused and the task goes to the owner instead: it is Blocked
//! with a plain reason, [`EventKind::TaskDelegationCapped`] is published (and
//! recorded in the audit trail), and the caller gets
//! [`TaskError::DelegationCapped`].
//!
//! The owner is never capped. An assignment by the owner is a decision, and
//! it starts the count again.

use super::TaskService;
use super::tasks::{task_payload, with};
use crate::actor::Actor;
use crate::error::TaskError;
use crate::model::{StatusReason, Task};
use crate::repo::DelegationRecord;
use crate::status::TaskStatus;
use aai_core::EventKind;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use serde_json::json;

/// Re-delegations a task may have before it goes to the owner, for a
/// company that has not set its own cap.
pub const DEFAULT_MAX_REDELEGATIONS: u32 = 3;

/// The highest cap the owner may set. Higher would make the cap meaningless.
const MAX_CAP: u32 = 100;

/// What an assignment would do to the task's delegation count.
pub(crate) enum Delegation {
    /// Within the cap: write this record once the assignment is saved.
    Allowed(DelegationRecord),
    /// Over the cap: the task goes to the owner.
    Capped { redelegations: u32, cap: u32 },
}

impl TaskService {
    /// The company's cap on re-delegations per task.
    pub async fn delegation_cap(&self, company: CompanyId) -> Result<u32, TaskError> {
        Ok(self
            .delegations()
            .cap(company)
            .await?
            .unwrap_or(DEFAULT_MAX_REDELEGATIONS))
    }

    /// Set the company's cap (`None`: back to the default). Only the owner
    /// may change it. Returns the cap now in force.
    pub async fn set_delegation_cap(
        &self,
        company: CompanyId,
        cap: Option<u32>,
    ) -> Result<u32, TaskError> {
        if self.actor() != Actor::Owner {
            return Err(TaskError::NotAuthorised(format!(
                "{} may not change the delegation cap: that is for the owner",
                self.actor()
            )));
        }
        if cap.is_some_and(|c| c > MAX_CAP) {
            return Err(TaskError::invalid(format!(
                "the delegation cap must be at most {MAX_CAP}"
            )));
        }
        let _guard = self.lock().await;
        self.delegations().set_cap(company, cap, self.now()).await?;
        let now = cap.unwrap_or(DEFAULT_MAX_REDELEGATIONS);
        self.publish(
            EventKind::SettingsChanged,
            format!("The owner set the re-delegation cap to {now}"),
            json!({"setting": "tasks.max_redelegations", "company_id": company, "value": now,
                   "default": cap.is_none()}),
        );
        Ok(now)
    }

    /// How many times the task has been re-delegated since the owner last
    /// assigned it.
    pub async fn redelegations(&self, task: TaskId) -> Result<u32, TaskError> {
        Ok(self.delegations().get(task).await?.redelegations)
    }

    /// Decide whether giving `task` to `to` stays within the cap.
    pub(crate) async fn check_delegation(
        &self,
        task: &Task,
        to: EmployeeId,
    ) -> Result<Delegation, TaskError> {
        let record = self.delegations().get(task.id).await?;
        if self.actor() == Actor::Owner {
            return Ok(Delegation::Allowed(DelegationRecord {
                last_assignee: Some(to),
                redelegations: 0,
            }));
        }
        let last = record.last_assignee.or(task.assignee);
        let passed_on = last.is_some_and(|l| l != to);
        let redelegations = record.redelegations + u32::from(passed_on);
        let cap = self.delegation_cap(task.company).await?;
        if redelegations > cap {
            return Ok(Delegation::Capped {
                redelegations: record.redelegations,
                cap,
            });
        }
        Ok(Delegation::Allowed(DelegationRecord {
            last_assignee: Some(to),
            redelegations,
        }))
    }

    pub(crate) async fn record_delegation(
        &self,
        task: TaskId,
        record: DelegationRecord,
    ) -> Result<(), TaskError> {
        Ok(self.delegations().put(task, record, self.now()).await?)
    }

    /// The cap was reached: hand the task to the owner and say so.
    pub(crate) async fn escalate_delegation(
        &self,
        task: &mut Task,
        attempted: EmployeeId,
        redelegations: u32,
        cap: u32,
    ) -> TaskError {
        let message = format!(
            "re-delegated {redelegations} time(s), the company's limit is {cap}: handed to the owner to decide who does it"
        );
        let blocked = if task.status.can_transition_to(TaskStatus::Blocked) {
            self.set_status(
                task,
                TaskStatus::Blocked,
                Some(StatusReason::manual(message.clone())),
                "delegation_cap",
            )
            .await
            .map(|_| true)
        } else {
            Ok(false)
        };
        let blocked = match blocked {
            Ok(b) => b,
            Err(e) => return e,
        };
        self.publish(
            EventKind::TaskDelegationCapped,
            format!("Task \"{}\" {message}", task.title),
            with(
                task_payload(task),
                json!({"redelegations": redelegations, "cap": cap, "attempted_assignee_id": attempted,
                       "needs": "owner", "blocked": blocked}),
            ),
        );
        TaskError::DelegationCapped {
            task: task.id,
            redelegations,
            cap,
        }
    }
}
