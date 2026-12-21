//! "Continue with ChatGPT" (`aai_app::admin`, `aai_gateway::chatgpt`). The
//! sign-in happens on OpenAI's website in the user's browser. No token, code
//! or sign-in address crosses this layer.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::admin::ChatGptSignInDone;
use aai_core::id::AccountId;
use aai_gateway::chatgpt::{FinishPage, PlanAccount, SignOutReport};
use aai_security::Action;
use tauri::State;

#[tauri::command]
pub async fn chatgpt_accounts(state: State<'_, AppState>) -> ApiResult<Vec<PlanAccount>> {
    Ok(state
        .app_action(Action::AccountView)
        .await?
        .gateway
        .chatgpt_accounts()
        .await?)
}

/// Opens the browser and resolves when the sign-in has ended. `page` is the
/// text the browser tab shows at the end, in the user's language.
#[tauri::command]
pub async fn chatgpt_sign_in(
    state: State<'_, AppState>,
    account_id: Option<AccountId>,
    page: FinishPage,
) -> ApiResult<ChatGptSignInDone> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_chatgpt_sign_in(&actor, account_id, page)
        .await?)
}

/// Ends the attempt waiting for the browser. False when there was none.
#[tauri::command]
pub async fn chatgpt_sign_in_cancel(state: State<'_, AppState>) -> ApiResult<bool> {
    state.app_action(Action::AccountManage).await?;
    Ok(state.core.gateway.cancel_chatgpt_sign_in())
}

#[tauri::command]
pub async fn chatgpt_sign_out(
    state: State<'_, AppState>,
    account_id: AccountId,
) -> ApiResult<SignOutReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_chatgpt_sign_out(&actor, account_id)
        .await?)
}

/// The owner's consent for employees to use the plan on their own.
#[tauri::command]
pub async fn chatgpt_set_background_use(
    state: State<'_, AppState>,
    account_id: AccountId,
    allowed: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_chatgpt_background_use(&actor, account_id, allowed)
        .await?)
}

#[tauri::command]
pub async fn chatgpt_welcome_seen(
    state: State<'_, AppState>,
    account_id: AccountId,
) -> ApiResult<()> {
    state.app_action(Action::AccountView).await?;
    Ok(state
        .core
        .gateway
        .set_chatgpt_welcome_seen(account_id)
        .await?)
}

/// Opens OpenAI's usage page in the default browser.
#[tauri::command]
pub async fn chatgpt_open_usage(state: State<'_, AppState>) -> ApiResult<()> {
    Ok(state.signed_in().await?.open_chatgpt_usage()?)
}
