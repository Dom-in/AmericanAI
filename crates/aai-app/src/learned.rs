//! "What your team has learned": the page over the learning loop
//! (`aai_workforce::improve`) and what the owner decides on it.
//!
//! Everything is about one company at a time. Each decision is made by a
//! signed-in person, authorised as `employee.update` on the employee the
//! lesson belongs to, and put on the audit trail before it is applied. None
//! of them can reach further than the text of a lesson.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_tasks::Actor as TaskActor;
pub use aai_workforce::{
    CompanyLearning, FailureItem, LearnedAction, LearnedId, LearnedItem, LearnedKind, LearnedState,
    ShareTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What the owner does with something learned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum LearnedDecision {
    /// Keep it whatever the numbers say; for advice, "I did this".
    Keep,
    /// Give it other words.
    Change { text: String },
    /// Stop using it.
    Forget,
    /// Take the latest step back.
    Undo,
    /// Give it to these colleagues as well.
    Share { with: Vec<EmployeeId> },
}

impl LearnedDecision {
    fn name(&self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Change { .. } => "change",
            Self::Forget => "forget",
            Self::Undo => "undo",
            Self::Share { .. } => "share",
        }
    }
}

impl AppCore {
    /// What a company's employees have learned, for a person who may view
    /// the company.
    pub async fn company_learning(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyLearning> {
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        self.org.get_company(company).await?;
        self.learning.company_learning(company).await
    }

    /// What was learned from one task, for a person who may view it.
    pub async fn task_learned(&self, actor: &Actor, task: TaskId) -> CoreResult<Vec<LearnedItem>> {
        let company = self.tasks.get_task(task).await?.company;
        self.security
            .require(
                actor,
                Action::TaskView,
                &Resource::Task {
                    company,
                    task: Some(task),
                },
            )
            .await?;
        self.learning.learned_from(task).await
    }

    /// Keep, change, forget, undo or pass on. Human only, authorised and audited.
    pub async fn learned_decide(
        &self,
        actor: &Actor,
        id: LearnedId,
        decision: LearnedDecision,
    ) -> CoreResult<()> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person decides on what was learned".into(),
            ));
        }
        let item = self.learning.learned_item(id).await?;
        // Passing a lesson on changes what each of those colleagues is given.
        let others: &[EmployeeId] = match &decision {
            LearnedDecision::Share { with } => with,
            _ => &[],
        };
        let checks: Vec<_> = std::iter::once(&item.employee_id)
            .chain(others)
            .map(|employee| {
                (
                    Action::EmployeeUpdate,
                    Resource::Employee {
                        company: item.company_id,
                        employee: Some(*employee),
                    },
                    json!({ "learned": decision.name(), "learned_id": id }),
                )
            })
            .collect();
        let owner = TaskActor::Owner;
        self.audited(actor, &checks, async {
            match &decision {
                LearnedDecision::Keep => self.learning.keep_learned(owner, id).await,
                LearnedDecision::Change { text } => {
                    self.learning.change_learned(owner, id, text).await
                }
                LearnedDecision::Forget => self.learning.forget_learned(owner, id).await,
                LearnedDecision::Undo => self.learning.undo_learned(owner, id).await,
                LearnedDecision::Share { with } => {
                    self.learning.share_learned(owner, id, with).await
                }
            }
        })
        .await
    }
}
