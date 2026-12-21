//! The main assistant: the owner's one conversation that delegates work to
//! companies and reports back. Steps that can create work are taken as the
//! signed-in human; `aai-app` authorises and audits them.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::assistant::AssistantThread;
use aai_assistant::{
    AssistantMessage, ConversationId, DelegationView, Proposal, ProposalId, Today, TurnOutcome,
};
use tauri::State;

/// The main conversation with its newest `limit` messages, and the pause switch.
#[tauri::command]
pub async fn assistant_conversation(
    state: State<'_, AppState>,
    limit: Option<u32>,
) -> ApiResult<AssistantThread> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant_thread(limit)
        .await?)
}

#[tauri::command]
pub async fn assistant_delegations(
    state: State<'_, AppState>,
    open_only: Option<bool>,
) -> ApiResult<Vec<DelegationView>> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant_delegations(open_only.unwrap_or(false))
        .await?)
}

/// Proposals, oldest first; open ones only unless `open_only` is false.
#[tauri::command]
pub async fn assistant_proposals(
    state: State<'_, AppState>,
    open_only: Option<bool>,
) -> ApiResult<Vec<Proposal>> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant_proposals(open_only.unwrap_or(true))
        .await?)
}

/// One owner message. Resolves once the assistant has replied (and
/// delegated or proposed).
#[tauri::command]
pub async fn assistant_send(
    state: State<'_, AppState>,
    conversation_id: ConversationId,
    text: String,
) -> ApiResult<TurnOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .assistant_send(&actor, conversation_id, &text)
        .await?)
}

#[tauri::command]
pub async fn assistant_set_pause(state: State<'_, AppState>, paused: bool) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.assistant_set_pause(&actor, paused).await?)
}

#[tauri::command]
pub async fn assistant_confirm_proposal(
    state: State<'_, AppState>,
    id: ProposalId,
) -> ApiResult<Vec<AssistantMessage>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.assistant_confirm_proposal(&actor, id).await?)
}

#[tauri::command]
pub async fn assistant_dismiss_proposal(
    state: State<'_, AppState>,
    id: ProposalId,
) -> ApiResult<()> {
    // The owner's assistant: only the owner or an admin decides.
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant_dismiss_proposal(id)
        .await?)
}

/// The Today panel: what needs the owner, what runs, what got done today.
#[tauri::command]
pub async fn assistant_today(state: State<'_, AppState>) -> ApiResult<Today> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant_today()
        .await?)
}

// ---- delegation history, clarifications and staff proposals ----------------
// (INTEGRATION_PLAN.md §2.9, §3.7.) Accepting a staff proposal is not
// connected yet: the accepted action must be carried out through the
// permissioned admin calls in aai-app first (Batch D).

#[tauri::command]
pub async fn assistant_delegation_history(
    state: State<'_, AppState>,
    company_id: Option<aai_core::id::CompanyId>,
    limit: u32,
) -> ApiResult<Vec<aai_assistant::DelegationRecord>> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant
        .delegation_history(company_id, limit)
        .await?)
}

#[tauri::command]
pub async fn assistant_clarifications(
    state: State<'_, AppState>,
    awaiting_only: bool,
) -> ApiResult<Vec<aai_assistant::Clarification>> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant
        .clarifications(awaiting_only)
        .await?)
}

/// Answer "which company?" for a waiting request, as the signed-in person.
#[tauri::command]
pub async fn assistant_choose_company(
    state: State<'_, AppState>,
    id: aai_assistant::ClarificationId,
    company_id: aai_core::id::CompanyId,
) -> ApiResult<Vec<AssistantMessage>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .assistant_choose_company(&actor, id, company_id)
        .await?)
}

#[tauri::command]
pub async fn assistant_dismiss_clarification(
    state: State<'_, AppState>,
    id: aai_assistant::ClarificationId,
) -> ApiResult<()> {
    Ok(state
        .reading(Readable::OwnerData)
        .await?
        .assistant
        .dismiss_clarification(id)
        .await?)
}

/// Ask the assistant to review a company's staffing now.
#[tauri::command]
pub async fn assistant_review_company(
    state: State<'_, AppState>,
    company_id: aai_core::id::CompanyId,
) -> ApiResult<aai_assistant::StaffReview> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .assistant_review_company(&actor, company_id)
        .await?)
}

/// Staff proposals of the companies the signed-in person may view.
#[tauri::command]
pub async fn assistant_staff_proposals(
    state: State<'_, AppState>,
    filter: aai_assistant::StaffFilter,
) -> ApiResult<Vec<aai_assistant::StaffProposal>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.assistant_staff_proposals(&actor, filter).await?)
}

/// Accept a staff proposal and carry it out as the signed-in person. The
/// returned proposal carries the recorded outcome (applied or failed).
#[tauri::command]
pub async fn assistant_accept_staff_proposal(
    state: State<'_, AppState>,
    id: aai_assistant::StaffProposalId,
    note: Option<String>,
    enable_automation: Option<bool>,
    timezone: Option<String>,
) -> ApiResult<aai_assistant::StaffProposal> {
    let actor = state.owner.current().await?.actor();
    let choices = aai_app::assistant::AcceptChoices {
        note,
        enable_automation: enable_automation.unwrap_or(false),
        timezone,
    };
    Ok(state
        .core
        .assistant_accept_staff_proposal(&actor, id, choices)
        .await?)
}

#[tauri::command]
pub async fn assistant_reject_staff_proposal(
    state: State<'_, AppState>,
    id: aai_assistant::StaffProposalId,
    note: Option<String>,
) -> ApiResult<aai_assistant::StaffProposal> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .assistant
        .reject_staff_proposal(id, &actor, note.as_deref())
        .await?)
}
