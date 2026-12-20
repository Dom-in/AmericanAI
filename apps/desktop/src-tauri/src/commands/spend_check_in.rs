//! Spend check-ins (aai-budget `check_in`): the amount at which a task asks
//! the owner once, and the answers. Reading needs a signed-in person who may
//! view the company. Changes are authorised by the budget gate
//! from the signed-in session's actor and written to the audit trail.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::spend_check_in::CheckInReply;
use aai_budget::{CheckInAnswer, Money, SpendCheckIn};
use aai_core::id::{CompanyId, TaskId};
use tauri::State;

/// The company's amount in micros of a US dollar; `null` when off.
#[tauri::command]
pub async fn spend_check_in_amount(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Option<i64>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.spend_check_in_amount(&actor, company_id).await?)
}

/// Set the amount, or turn check-ins off with `null`.
#[tauri::command]
pub async fn spend_check_in_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    amount: Option<Money>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    let audit = state
        .core
        .budget
        .set_check_in_amount(company_id, amount, &actor)
        .await?;
    state.core.record_budget_change(&actor, &audit).await;
    Ok(())
}

/// Tasks of the company that wait on a check-in.
#[tauri::command]
pub async fn spend_check_ins(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<SpendCheckIn>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.spend_check_ins(&actor, company_id).await?)
}

#[tauri::command]
pub async fn spend_check_in_answer(
    state: State<'_, AppState>,
    task_id: TaskId,
    answer: CheckInAnswer,
) -> ApiResult<CheckInReply> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .answer_spend_check_in(&actor, task_id, answer)
        .await?)
}
