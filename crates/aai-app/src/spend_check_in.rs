//! Answering a spend check-in (aai-budget `check_in`): the gate authorises
//! and stores the answer, this writes the audit entry and, on "keep going",
//! starts the waiting task again instead of leaving it to the next retry.
//! Reading is for people who may view the company.

use crate::AppCore;
use aai_budget::{CheckInAnswer, SpendCheckIn};
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreResult, Event, EventKind};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;

/// A stored answer and what became of the task.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckInReply {
    pub check_in: SpendCheckIn,
    /// Work on the task was started again.
    pub resumed: bool,
    /// Why it was not, after "keep going" (emergency stop, a pause, the
    /// employee is busy). The answer is stored either way.
    pub not_resumed: Option<String>,
}

impl AppCore {
    /// The amount at which a task of the company asks, in micros; `None`: off.
    pub async fn spend_check_in_amount(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Option<i64>> {
        self.may_view_check_ins(actor, company).await?;
        Ok(self.budget.check_in_amount(company).await?)
    }

    /// The company's tasks that wait on a check-in.
    pub async fn spend_check_ins(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<SpendCheckIn>> {
        self.may_view_check_ins(actor, company).await?;
        Ok(self.budget.check_ins(company).await?)
    }

    async fn may_view_check_ins(&self, actor: &Actor, company: CompanyId) -> CoreResult<()> {
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        Ok(())
    }

    pub async fn answer_spend_check_in(
        &self,
        actor: &Actor,
        task: TaskId,
        answer: CheckInAnswer,
    ) -> CoreResult<CheckInReply> {
        let done = self.budget.answer_check_in(task, answer, actor).await?;
        self.record_budget_change(actor, &done.audit).await;
        self.bus.publish(Event::new(
            EventKind::BudgetIncidentResolved,
            "A spend check-in was answered",
            json!({ "company_id": done.check_in.company, "task_id": task }),
        ));
        let not_resumed = match answer {
            CheckInAnswer::KeepPaused => None,
            CheckInAnswer::KeepGoing => self
                .start_task_work(task)
                .await
                .err()
                .map(|e| e.to_string()),
        };
        Ok(CheckInReply {
            resumed: answer == CheckInAnswer::KeepGoing && not_resumed.is_none(),
            not_resumed,
            check_in: done.check_in,
        })
    }
}
