//! Claims that prevent duplicate work, and what workers attach to a task:
//! links, completion reports and self-reported progress notes.

use super::tasks::{task_payload, with as merge};
use super::{TaskService, required_text};
use crate::actor::Actor;
use crate::error::TaskError;
use crate::ids::LinkId;
use crate::links::{NewLink, TaskLink};
use crate::model::{CompletionReport, ProgressNote, Task};
use crate::status::TaskStatus;
use aai_core::EventKind;
use aai_core::id::{EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// A won claim: the task now belongs to the employee and is InProgress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    /// The task as stored after the claim.
    pub task: Task,
    pub employee: EmployeeId,
    /// `Ready` (taken from the pool) or `Assigned` (it was already theirs).
    pub from: TaskStatus,
    pub claimed_at: DateTime<Utc>,
}

const MAX_REFERENCE_LEN: usize = 2048;
const MAX_NOTE_LEN: usize = 2000;

impl TaskService {
    /// Atomically take a task and start it, so that two agents can never both
    /// start the same task.
    ///
    /// The claim wins only if, at the instant of one compare-and-set
    /// `UPDATE`, the task is Ready and unowned, or Assigned to this very
    /// employee, and none of its dependencies is open (incomplete and not
    /// overridden). A won claim makes the employee the assignee and the task
    /// InProgress. Because the winning write leaves the task InProgress, a
    /// second claim always loses, including one by the same employee: a
    /// claim is a start, and a task is started once.
    ///
    /// A lost claim changes nothing and returns
    /// [`TaskError::ClaimRejected`] naming the current holder and status.
    /// The history entry is attributed to the employee unless this handle
    /// acts as someone else. A handle acting as an employee may only claim
    /// for that same employee.
    pub async fn claim(&self, task: TaskId, employee: EmployeeId) -> Result<Claim, TaskError> {
        let svc = match self.actor() {
            // The claim is the worker's; whatever set it in motion stays recorded.
            Actor::System => match self.origin() {
                Some(origin) => self.acting_with_origin(Actor::Employee(employee), origin.clone()),
                None => self.acting_as(Actor::Employee(employee)),
            },
            // An employee claims for themselves only: taking work on someone
            // else's behalf is an assignment, which is a manager's decision.
            Actor::Employee(e) if e != employee => {
                return Err(TaskError::NotAuthorised(format!(
                    "employee {e} may not claim task {task} for employee {employee}: a claim is made by the worker themselves"
                )));
            }
            Actor::Employee(_) | Actor::Owner => self.clone(),
        };
        let _guard = svc.lock().await;
        let before = svc.require_task(task).await?;
        svc.check_employee(employee, before.company).await?;
        let at = svc.now();
        let Some(from) = svc
            .tasks()
            .try_claim_with_origin(
                task,
                before.company,
                employee,
                at,
                svc.actor(),
                svc.origin(),
            )
            .await?
        else {
            let now = svc.require_task(task).await?;
            let reason = match (now.status, now.assignee) {
                (TaskStatus::Ready | TaskStatus::Assigned, _)
                    if !svc.incomplete_dependencies(task).await?.is_empty() =>
                {
                    "it has incomplete dependencies".to_string()
                }
                (TaskStatus::Assigned, Some(holder)) if holder != employee => {
                    format!("it is assigned to employee {holder}")
                }
                (status, Some(holder)) if status.is_work() => {
                    format!("employee {holder} is already working on it ({status})")
                }
                (status, _) => format!("it is {status}, not ready to be started"),
            };
            return Err(TaskError::ClaimRejected {
                task,
                employee,
                holder: now.assignee,
                status: now.status,
                reason,
            });
        };
        let claimed = svc.require_task(task).await?;
        if from == TaskStatus::Ready {
            svc.publish(
                EventKind::TaskAssigned,
                format!(
                    "Task \"{}\" claimed by {}",
                    claimed.title,
                    svc.employee_label(employee).await
                ),
                merge(
                    task_payload(&claimed),
                    json!({"previous_assignee_id": null}),
                ),
            );
        }
        svc.publish(
            EventKind::TaskStatusChanged,
            format!(
                "Task \"{}\" moved from {from} to {}",
                claimed.title, claimed.status
            ),
            merge(
                task_payload(&claimed),
                json!({"from": from, "to": claimed.status, "reason": null, "cause": "claimed"}),
            ),
        );
        if let Some(milestone) = claimed.milestone {
            svc.sync_milestone(milestone).await?;
        }
        Ok(Claim {
            task: claimed,
            employee,
            from,
            claimed_at: at,
        })
    }

    /// Attach a related file, commit, pull request, URL or run to a task.
    /// Adding a `(kind, reference)` the task already holds returns the existing link.
    /// An employee may only link to tasks assigned to them or that they manage.
    pub async fn add_link(&self, task: TaskId, new: NewLink) -> Result<TaskLink, TaskError> {
        let _guard = self.lock().await;
        let t = self.require_task(task).await?;
        self.contributor(&t, "add a link to")?;
        let reference = required_text("link reference", &new.reference)?;
        if reference.len() > MAX_REFERENCE_LEN {
            return Err(TaskError::invalid(format!(
                "link reference must be at most {MAX_REFERENCE_LEN} bytes"
            )));
        }
        let link = TaskLink {
            id: LinkId::new(),
            task,
            kind: new.kind,
            reference,
            title: new.title.trim().to_string(),
            added_by: self.actor(),
            created_at: self.now(),
        };
        if !self.links().insert_link(&link).await? {
            return self
                .links()
                .links_of(task)
                .await?
                .into_iter()
                .find(|l| l.kind == link.kind && l.reference == link.reference)
                .ok_or_else(|| TaskError::not_found("link", &link.reference));
        }
        self.publish(
            EventKind::TaskUpdated,
            format!(
                "Linked {} {} to task \"{}\"",
                link.kind.as_str(),
                link.reference,
                t.title
            ),
            merge(
                task_payload(&t),
                json!({"change": "link_added", "link_id": link.id, "kind": link.kind, "reference": link.reference}),
            ),
        );
        Ok(link)
    }

    /// Remove a link from its task. Same authorization as [`Self::add_link`].
    pub async fn remove_link(&self, link: LinkId) -> Result<(), TaskError> {
        let _guard = self.lock().await;
        let existing = self
            .links()
            .get_link(link)
            .await?
            .ok_or_else(|| TaskError::not_found("link", link))?;
        let t = self.require_task(existing.task).await?;
        self.contributor(&t, "remove a link from")?;
        if !self.links().delete_link(link).await? {
            return Err(TaskError::not_found("link", link));
        }
        self.publish(
            EventKind::TaskUpdated,
            format!(
                "Removed {} {} from task \"{}\"",
                existing.kind.as_str(),
                existing.reference,
                t.title
            ),
            merge(
                task_payload(&t),
                json!({"change": "link_removed", "link_id": link, "kind": existing.kind, "reference": existing.reference}),
            ),
        );
        Ok(())
    }

    /// A task's links, oldest first.
    pub async fn list_links(&self, task: TaskId) -> Result<Vec<TaskLink>, TaskError> {
        self.require_task(task).await?;
        Ok(self.links().links_of(task).await?)
    }

    /// Store the structured hand-in for a task alongside its result, without
    /// changing its status. The report documents the work; completion is
    /// still decided by evidence. (A report can also be supplied inside the
    /// `TaskResult` passed to `complete`.)
    pub async fn record_completion_report(
        &self,
        task: TaskId,
        report: CompletionReport,
    ) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        self.contributor(&t, "record a completion report on")?;
        if t.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {} and its result can no longer be changed",
                t.title, t.status
            )));
        }
        let clean = |items: Vec<String>| -> Vec<String> {
            items
                .into_iter()
                .map(|i| i.trim().to_string())
                .filter(|i| !i.is_empty())
                .collect()
        };
        let report = CompletionReport {
            summary: required_text("completion report summary", &report.summary)?,
            what_changed: clean(report.what_changed),
            how_verified: clean(report.how_verified),
            follow_ups: clean(report.follow_ups),
        };
        let follow_ups = report.follow_ups.len();
        t.result
            .get_or_insert_with(Default::default)
            .completion_report = Some(report);
        t.updated_at = self.now();
        self.save_task(&t).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Completion report recorded for task \"{}\"", t.title),
            merge(
                task_payload(&t),
                json!({"change": "completion_report_recorded", "follow_ups": follow_ups}),
            ),
        );
        Ok(t)
    }

    /// Store (or clear) what the worker says about its progress. The note is
    /// kept verbatim, attributed to this handle's actor and flagged
    /// `self_reported`; it never feeds any computed progress figure. An
    /// employee may only note progress on tasks assigned to them or that they manage.
    pub async fn set_progress_note(
        &self,
        task: TaskId,
        note: Option<String>,
    ) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        self.contributor(&t, "note progress on")?;
        let text = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        if let Some(text) = &text
            && text.chars().count() > MAX_NOTE_LEN
        {
            return Err(TaskError::invalid(format!(
                "a progress note must be at most {MAX_NOTE_LEN} characters"
            )));
        }
        if text.is_none() && t.progress_note.is_none() {
            return Ok(t);
        }
        let at = self.now();
        t.progress_note = text.map(|text| ProgressNote {
            text,
            by: self.actor(),
            at,
            self_reported: true,
        });
        t.updated_at = at;
        self.save_task(&t).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Progress note updated for task \"{}\"", t.title),
            merge(
                task_payload(&t),
                json!({"change": "progress_note", "self_reported": true,
                       "note": t.progress_note.as_ref().map(|n| n.text.clone())}),
            ),
        );
        Ok(t)
    }
}
