//! Completion reviews: the owner checks finished work against its acceptance
//! criteria and completes it, or sends it back with feedback.
//!
//! Both are human decisions. The actor comes from the signed-in session held
//! by the desktop command layer; the security service authorises each one
//! (`task.update` on the task) and records it in the audit trail before the
//! task changes. An AI employee or the system is refused.

use crate::AppCore;
use crate::learning::ReviewOutcome;
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_tasks::{Evidence, EvidenceKind, Task, TaskPatch, TaskStatus, Transition};
use serde::Deserialize;
use serde_json::json;

/// The owner's verdict on one acceptance criterion.
#[derive(Debug, Clone, Deserialize)]
pub struct CriterionVerdict {
    pub index: usize,
    /// What the owner checked. Stored as the evidence description.
    #[serde(default)]
    pub note: Option<String>,
}

impl AppCore {
    /// The owner has checked the listed acceptance criteria. Records owner
    /// evidence for each and completes the task; the task engine still refuses
    /// if any criterion is left without passing evidence. A task whose pull
    /// request is not merged yet is returned still in review and completes by
    /// itself after the merge (see `merged_done`).
    ///
    /// A human decision, like approving a held tool call: `actor` comes from
    /// the signed-in session in the desktop command layer. The security
    /// service authorises it (`task.update` on the task) and records it in the
    /// audit trail before anything changes; if the change is then refused,
    /// that is recorded too.
    pub async fn review_complete(
        &self,
        actor: &Actor,
        task_id: TaskId,
        verified: Vec<CriterionVerdict>,
    ) -> CoreResult<Task> {
        let task = self.owner_tasks().get_task(task_id).await?;
        let criteria: Vec<usize> = verified.iter().map(|v| v.index).collect();
        let resource = review_resource(&task);
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &resource,
                json!({ "review": "complete", "criteria_verified": criteria }),
            )
            .await?;
        let outcome = self.apply_review_complete(task, verified).await;
        self.audit_review_failure(actor, &resource, "complete", &outcome)
            .await;
        outcome
    }

    async fn apply_review_complete(
        &self,
        task: Task,
        verified: Vec<CriterionVerdict>,
    ) -> CoreResult<Task> {
        let tasks = self.owner_tasks();
        let task_id = task.id;
        let mut result = task.result.clone().unwrap_or_default();
        for v in &verified {
            if v.index >= task.spec.acceptance_criteria.len() {
                return Err(CoreError::Invalid(format!(
                    "the task has no acceptance criterion #{}",
                    v.index + 1
                )));
            }
            // An earlier owner verdict on the same criterion is replaced, not stacked.
            result.evidence.retain(|e| {
                !(e.criterion_index == Some(v.index)
                    && e.kind == EvidenceKind::Manual
                    && e.verified_by.is_none())
            });
            result.evidence.push(Evidence {
                criterion_index: Some(v.index),
                kind: EvidenceKind::Manual,
                description: v
                    .note
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Checked and accepted by the owner")
                    .to_string(),
                passed: true,
                verified_by: None,
                reference: None,
            });
        }
        // The owner may have merged a moment ago: ask before deciding.
        self.refresh_task_pull_requests(task_id).await?;
        let done = tasks
            .complete_or_await_merge(task_id, result)
            .await?
            .into_task();
        self.keep_after_acceptance(&done).await;
        self.learn_from_review(
            aai_tasks::Actor::Owner,
            task_id,
            ReviewOutcome::Accepted { note: None },
        )
        .await;
        if let Some(run) = self.engine.store().list_for_task(task_id).await?.pop() {
            self.record_task_outcome(&done, &run, true).await;
            self.offer_repeated_work(&done, &run).await;
        }
        Ok(done)
    }

    /// Send reviewed work back. The feedback is recorded as the reason for the
    /// status change and appended to the task description, which is what the
    /// next attempt is given. With `restart`, work starts again immediately.
    ///
    /// Human only, authorised and audited like [`AppCore::review_complete`].
    pub async fn review_send_back(
        &self,
        actor: &Actor,
        task_id: TaskId,
        feedback: &str,
        restart: bool,
    ) -> CoreResult<Task> {
        let feedback = feedback.trim();
        if feedback.is_empty() {
            return Err(CoreError::Invalid(
                "say what needs to change before sending the work back".into(),
            ));
        }
        let task = self.owner_tasks().get_task(task_id).await?;
        let resource = review_resource(&task);
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &resource,
                json!({ "review": "send_back", "feedback": feedback, "restart": restart }),
            )
            .await?;
        let outcome = self.apply_review_send_back(task, feedback, restart).await;
        self.audit_review_failure(actor, &resource, "send_back", &outcome)
            .await;
        outcome
    }

    async fn apply_review_send_back(
        &self,
        task: Task,
        feedback: &str,
        restart: bool,
    ) -> CoreResult<Task> {
        let tasks = self.owner_tasks();
        let task_id = task.id;
        if !matches!(task.status, TaskStatus::Reviewing | TaskStatus::Testing) {
            return Err(CoreError::Conflict(format!(
                "task \"{}\" is {} and is not awaiting review",
                task.title, task.status
            )));
        }
        let sent = tasks
            .transition(
                task_id,
                Transition::to(TaskStatus::InProgress)
                    .with_reason(format!("Sent back by the owner: {feedback}")),
            )
            .await?
            .task;
        let mut description = sent.description.trim_end().to_string();
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str(&format!(
            "Review feedback from the owner ({}): {feedback}",
            aai_core::now().format("%Y-%m-%d %H:%M UTC")
        ));
        let updated = tasks
            .update_task(
                task_id,
                TaskPatch {
                    description: Some(description),
                    ..Default::default()
                },
            )
            .await?;
        // Learned before the work restarts, so the next attempt is given the lesson.
        self.learn_from_review(
            aai_tasks::Actor::Owner,
            task_id,
            ReviewOutcome::SentBack {
                feedback: feedback.to_string(),
            },
        )
        .await;
        if let Some(run) = self.engine.store().list_for_task(task_id).await?.pop() {
            self.record_task_outcome(&updated, &run, false).await;
        }
        if restart {
            self.start_task_work(task_id).await?;
        }
        Ok(updated)
    }

    /// An authorised review that did not go through is added to the audit
    /// trail as `failed`, next to the entry that allowed it.
    async fn audit_review_failure(
        &self,
        actor: &Actor,
        resource: &Resource,
        review: &str,
        outcome: &CoreResult<Task>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(actor, Action::TaskUpdate, resource, AuditOutcome::Failed)
            .with_reason(e.to_string())
            .with_details(json!({ "review": review }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, review, "could not record that a review was not applied");
        }
    }
}

/// The task a review decides on, as the security service sees it.
fn review_resource(task: &Task) -> Resource {
    Resource::Task {
        company: task.company,
        task: Some(task.id),
    }
}
