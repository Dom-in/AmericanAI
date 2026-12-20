//! Questions employees ask the owner (aai-app questions.rs). aai-app checks
//! the signed-in person and their companies, and audits every answer. An
//! answer is never a tool approval.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::questions::{AnsweredQuestion, QuestionAnswer, QuestionView};
use aai_core::id::CompanyId;
use tauri::State;

/// The questions waiting for an answer, longest wait first.
#[tauri::command]
pub async fn questions_open(
    state: State<'_, AppState>,
    company: Option<CompanyId>,
) -> ApiResult<Vec<QuestionView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.questions_open(&actor, company).await?)
}

#[tauri::command]
pub async fn question_answer(
    state: State<'_, AppState>,
    id: String,
    answer: QuestionAnswer,
) -> ApiResult<AnsweredQuestion> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.answer_question(&actor, &id, answer).await?)
}
