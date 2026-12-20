//! Questions employees ask the owner, the owner's side: the open ones and
//! answering them (the asking side is `aai-workforce/src/questions`).
//!
//! Seeing and answering a question needs the permission a note needs
//! (`run.note`: a signed-in person, role and company scope). The list leaves
//! out what the person may not see; a refused answer is audited by the
//! security service. Every answer is audited as `question.answer`.
//!
//! **An answer is guidance, never a tool approval.** It goes to the employee
//! as text. It decides no held call, changes no grant or budget, and the
//! approval commands do not accept a question's id. No question is ever
//! answered by a timer.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_security::{Action, Actor, Confidence, Resource, find_secrets};
use aai_workforce::{AnswerOutcome, QUESTION_PREFIX, QuestionStore};
pub use aai_workforce::{EmployeeQuestion, QuestionAnswer, QuestionChoice, QuestionStatus};
use serde::Serialize;
use serde_json::json;

/// A question with the names the card shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuestionView {
    #[serde(flatten)]
    pub question: EmployeeQuestion,
    pub employee_name: String,
    pub employee_title: String,
    pub company_name: String,
    pub task_title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnsweredQuestion {
    pub question: EmployeeQuestion,
    /// Whether the employee carries on now.
    pub resumed: bool,
    /// Why not, when it does not. The answer is kept either way.
    pub not_resumed_reason: Option<String>,
}

fn resource(q: &EmployeeQuestion) -> Resource {
    Resource::Run {
        company: Some(q.company_id),
        run: Some(q.run_id),
    }
}

/// An answer goes into the run's transcript and to the model's provider.
fn refuse_secrets(answer: &QuestionAnswer) -> CoreResult<()> {
    let text = match answer {
        QuestionAnswer::Text { text } => text.as_str(),
        QuestionAnswer::Choice { text, .. } => text.as_deref().unwrap_or_default(),
        QuestionAnswer::LeaveToEmployee => return Ok(()),
    };
    if find_secrets(text)
        .iter()
        .any(|f| f.confidence == Confidence::High)
    {
        return Err(CoreError::Invalid(
            "this looks like a password or key, and an answer is sent to the employee's AI model; nothing was sent"
                .into(),
        ));
    }
    Ok(())
}

/// Whether `run` is held by a question to the owner, not by a tool approval.
pub(crate) fn waits_for_answer(run: &aai_runtime::Run) -> bool {
    run.state
        .awaiting_approval
        .as_ref()
        .is_some_and(|a| a.approval_id.starts_with(QUESTION_PREFIX))
}

impl AppCore {
    fn question_store(&self) -> QuestionStore {
        QuestionStore::new(self.db.pool().clone())
    }

    /// The questions waiting for an answer that `actor` may answer, longest
    /// wait first.
    pub async fn questions_open(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<QuestionView>> {
        let mut scope = self.read_scope(actor, Action::RunNote);
        let mut out = Vec::new();
        for q in self.question_store().open().await? {
            if company.is_some_and(|c| c != q.company_id) {
                continue;
            }
            if !scope.shows(Some(q.company_id)).await? {
                continue;
            }
            let id = q.id.clone();
            match self.question_view(q).await {
                Ok(view) => out.push(view),
                // One damaged record must not hide the other questions.
                Err(e) => {
                    tracing::error!(question = %id, error = %e, "an open question could not be shown")
                }
            }
        }
        Ok(out)
    }

    async fn question_view(&self, question: EmployeeQuestion) -> CoreResult<QuestionView> {
        let employee = self.org.get_employee(question.employee_id).await?;
        let company = self.org.get_company(question.company_id).await?;
        let task = self.tasks.get_task(question.task_id).await?;
        Ok(QuestionView {
            employee_name: employee.name,
            employee_title: employee.title,
            company_name: company.name,
            task_title: task.title,
            question,
        })
    }

    /// Answer a question as `actor` and let the employee carry on. The run
    /// continues the usual way: pauses, budgets and the emergency stop hold
    /// it as they hold any other work, and the answer waits for it.
    pub async fn answer_question(
        &self,
        actor: &Actor,
        id: &str,
        answer: QuestionAnswer,
    ) -> CoreResult<AnsweredQuestion> {
        let store = self.question_store();
        let asked = store
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("question", id))?;
        self.security
            .require(actor, Action::RunNote, &resource(&asked))
            .await?;
        let Some(person) = actor.human() else {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can answer a question".into(),
            ));
        };
        refuse_secrets(&answer)?;
        let by = format!("user:{}", person.user_id());
        let question = match store.answer(id, &answer, &by).await? {
            AnswerOutcome::Recorded(q) => *q,
            AnswerOutcome::NotOpen => {
                return Err(CoreError::Conflict(
                    "this question was already answered, or the work it was about has ended".into(),
                ));
            }
        };
        self.record_change(
            actor,
            ChangeRecord::new("question.answer", "question")
                .id(&question.id)
                .company(question.company_id)
                .details(json!({
                    "question": question.question,
                    "status": question.status,
                    "choice": question.answer_choice.and_then(|i| question.choices.get(i)).map(|c| &c.label),
                    "text": question.answer_text,
                    "employee_id": question.employee_id,
                    "task_id": question.task_id,
                    "run_id": question.run_id,
                })),
        )
        .await;
        // Ids only: the texts stay in the question and the audit trail.
        self.bus.publish(Event::new(
            EventKind::TaskUpdated,
            "The owner answered an employee's question".to_string(),
            json!({
                "task_id": question.task_id, "company_id": question.company_id, "run_id": question.run_id,
                "employee_id": question.employee_id, "question_id": question.id, "change": "question_answered",
            }),
        ));
        let (resumed, not_resumed_reason) = self.continue_answered(&question).await;
        Ok(AnsweredQuestion {
            question,
            resumed,
            not_resumed_reason,
        })
    }

    async fn continue_answered(&self, q: &EmployeeQuestion) -> (bool, Option<String>) {
        if self.is_stopped() {
            return (false, Some("emergency stop is engaged".into()));
        }
        match self.engine.store().get(q.run_id).await {
            Ok(run) => self.continue_if_decided(&run).await,
            Err(e) => (false, Some(e.to_string())),
        }
    }
}
