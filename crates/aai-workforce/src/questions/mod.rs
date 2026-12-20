//! Questions an employee asks the owner.
//!
//! 1. The employee calls `owner.ask` ([`AskOwnerTool`]) with a question, two
//!    to five choices, the one it recommends and why. The call goes through
//!    the tool registry like any other; running it only stores the question.
//! 2. [`QuestionTools`], in front of the run's tools, then holds the call, so
//!    the run stops without using a model until there is an answer.
//! 3. A verified person answers (aai-app `questions`): a choice, their own
//!    words, or "you decide". The run continues from that call and reads the
//!    answer as its result.
//!
//! **An answer is not an approval.** A question is never in `tool_approvals`
//! and nothing that decides approvals reads this table. The answer is text
//! for the model; every later call is checked as before. A question has no
//! timeout and never answers itself.

mod store;
mod tool;

pub use store::{
    AnswerOutcome, EmployeeQuestion, MAX_ANSWER_CHARS, NewQuestion, QuestionAnswer, QuestionChoice,
    QuestionStatus, QuestionStore,
};
pub use tool::{AskOwnerTool, OWNER_ASK};

use aai_gateway::ToolSpec;
use aai_runtime::{ApprovalResolution, Run, ToolEffect, ToolExecutor, ToolOutput};
use async_trait::async_trait;
use std::sync::Arc;

/// Marks the id a held run waits for as a question, so that it can never be
/// read as the id of an approval request.
pub const QUESTION_PREFIX: &str = aai_runtime::QUESTION_HOLD_PREFIX;

const MODEL_NAME: &str = "owner_ask";

/// The id a run waiting for `question` holds.
pub fn hold_id(question: &str) -> String {
    format!("{QUESTION_PREFIX}{question}")
}

/// What the employee reads once its question is answered; `None` while open.
pub fn answer_text(q: &EmployeeQuestion) -> Option<String> {
    let said = match q.status {
        QuestionStatus::Open => return None,
        QuestionStatus::LeftToEmployee => {
            "The owner leaves this to you. Choose what serves the task best and say in your result what you chose."
                .to_string()
        }
        QuestionStatus::Answered => {
            let chosen = q.answer_choice.and_then(|i| q.choices.get(i));
            match (chosen, q.answer_text.as_deref()) {
                (Some(c), Some(words)) => {
                    format!("The owner chose: {}\nThe owner added: {words}", c.label)
                }
                (Some(c), None) => format!("The owner chose: {}", c.label),
                (None, words) => format!("The owner answered: {}", words.unwrap_or_default()),
            }
        }
    };
    Some(format!(
        "{said}\n\nThis answers your question \"{}\". It is guidance, not an approval: it does not \
         change your tools, permissions or budget, and every action is still checked the same way.",
        q.question
    ))
}

/// The run's tools, with `owner.ask` made to wait for its answer.
pub struct QuestionTools {
    inner: Arc<dyn ToolExecutor>,
    store: QuestionStore,
}

impl QuestionTools {
    pub fn new(inner: Arc<dyn ToolExecutor>, store: QuestionStore) -> Self {
        Self { inner, store }
    }
}

#[async_trait]
impl ToolExecutor for QuestionTools {
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        self.inner.specs(run)
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        self.inner.effect(tool)
    }

    fn repeat_exempt(&self, tool: &str) -> bool {
        self.inner.repeat_exempt(tool)
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        let out = self.inner.execute(run, tool, arguments).await;
        if (tool != OWNER_ASK && tool != MODEL_NAME)
            || out.is_error
            || out.cancelled
            || out.held_for_approval.is_some()
        {
            return out;
        }
        match self.store.open_for_run(run.id).await {
            // The question is the reason the run and its task show while waiting.
            Ok(Some(q)) => ToolOutput::held(q.question.clone(), hold_id(&q.id)),
            Ok(None) => ToolOutput::error(
                "ERROR [question_not_stored]: the question could not be found after it was asked; ask again",
            ),
            Err(e) => {
                tracing::error!(run = %run.id, error = %e, "could not read the question a run has just asked");
                ToolOutput::error(format!(
                    "ERROR [question_not_stored]: the question could not be read back: {e}"
                ))
            }
        }
    }

    async fn approval_resolution(
        &self,
        run: &Run,
        approval_id: &str,
    ) -> Option<ApprovalResolution> {
        let Some(id) = approval_id.strip_prefix(QUESTION_PREFIX) else {
            return self.inner.approval_resolution(run, approval_id).await;
        };
        match self.store.get(id).await {
            Ok(Some(q)) if q.run_id == run.id => {
                answer_text(&q).map(|text| ApprovalResolution::Answered { text })
            }
            Ok(_) => {
                tracing::error!(run = %run.id, question = %id, "a run waits for a question that is not its own or is gone");
                None
            }
            Err(e) => {
                tracing::warn!(question = %id, error = %e, "could not look up a question");
                None
            }
        }
    }
}
