//! Learning from reviews: what an employee was told when its work was sent
//! back, accepted with verified criteria, or failed repeatedly becomes a
//! lesson that later runs of the same employee are given.
//!
//! Recording happens as a side effect of the review decisions (see
//! `reviews` and `work`) and never changes their outcome: a lesson that
//! cannot be recorded is logged, the decision stands. Deleting a lesson and
//! switching learning off are owner decisions, authorised and audited like
//! reviews (`employee.update` on the employee).

use crate::AppCore;
use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
pub use aai_memory::{Lesson, MemoryId};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_workforce::LearningResult;
pub use aai_workforce::{ReviewOutcome, ReviewStats, StatsPeriod};
use serde_json::json;

impl AppCore {
    /// Learn from a review decision that has just been applied. Best effort:
    /// failures are logged and the decision is not affected.
    pub(crate) async fn learn_from_review(
        &self,
        by: aai_tasks::Actor,
        task: TaskId,
        outcome: ReviewOutcome,
    ) {
        match self.learning.record_review(by, task, outcome).await {
            Ok(LearningResult::Recorded { employee, .. }) => {
                tracing::info!(task = %task, employee = %employee, "lesson recorded from review");
            }
            Ok(LearningResult::Skipped { reason, .. }) => {
                tracing::debug!(task = %task, ?reason, "nothing learned from review");
            }
            Err(e) => {
                tracing::warn!(task = %task, error = %e, "could not record a lesson from the review");
            }
        }
    }

    /// The employee's lessons, strongest first, with where each came from.
    pub async fn employee_lessons(&self, employee: EmployeeId) -> CoreResult<Vec<Lesson>> {
        self.org.get_employee(employee).await?;
        self.learning.lessons(employee).await
    }

    /// First-pass acceptance and send-backs, overall and per week, from the
    /// recorded task history. `first_pass_rate` is `None` until a review exists.
    pub async fn employee_review_stats(&self, employee: EmployeeId) -> CoreResult<ReviewStats> {
        self.org.get_employee(employee).await?;
        self.learning
            .review_stats(employee, StatsPeriod::Week)
            .await
    }

    /// Delete one of the employee's lessons. Human only, authorised and audited.
    pub async fn lesson_delete(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        lesson: MemoryId,
    ) -> CoreResult<()> {
        let resource = self.learning_employee_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "lesson": "delete", "lesson_id": lesson.to_string() }),
            )
            .await?;
        let outcome = match self
            .learning
            .delete_lesson(aai_tasks::Actor::Owner, employee, lesson)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(CoreError::NotFound {
                entity: "lesson",
                id: lesson.to_string(),
            }),
            Err(e) => Err(e),
        };
        self.audit_learning_failure(actor, &resource, "delete", &outcome)
            .await;
        outcome
    }

    /// Switch learning on or off for an employee. Off: nothing new is learned
    /// and no lessons are given to its runs; existing lessons are kept.
    /// Human only, authorised and audited.
    pub async fn learning_set_enabled(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        enabled: bool,
    ) -> CoreResult<()> {
        let resource = self.learning_employee_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "learning": if enabled { "on" } else { "off" } }),
            )
            .await?;
        let outcome = self
            .learning
            .set_learning_enabled(aai_tasks::Actor::Owner, employee, enabled)
            .await;
        self.audit_learning_failure(actor, &resource, "set_enabled", &outcome)
            .await;
        outcome
    }

    async fn learning_employee_resource(&self, employee: EmployeeId) -> CoreResult<Resource> {
        let e = self.org.get_employee(employee).await?;
        Ok(Resource::Employee {
            company: e.company_id,
            employee: Some(employee),
        })
    }

    /// An authorised change that did not go through is recorded as `failed`.
    async fn audit_learning_failure(
        &self,
        actor: &Actor,
        resource: &Resource,
        change: &str,
        outcome: &CoreResult<()>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            Action::EmployeeUpdate,
            resource,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "learning": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that a learning change was not applied");
        }
    }
}
