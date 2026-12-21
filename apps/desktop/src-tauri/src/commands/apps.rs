//! Apps (integrations) from the Marketplace. Reading is open to the webview;
//! connecting, testing, accepting tools and disconnecting are made as the
//! signed-in session and authorised and audited by `AppCore` (see
//! `aai_app::extensions::apps`). Credentials pass through here once, on
//! connect, straight to the credential store; nothing returns them.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::extensions::apps::{AppConnectionView, AppsOverview, ConnectAppInput, GithubUse};
use aai_git::GitAccountId;
use tauri::State;

#[tauri::command]
pub async fn apps_list(state: State<'_, AppState>) -> ApiResult<AppsOverview> {
    Ok(state.signed_in().await?.apps().await?)
}

#[tauri::command]
pub async fn app_connect(
    state: State<'_, AppState>,
    input: ConnectAppInput,
) -> ApiResult<AppConnectionView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.app_connect(&actor, input).await?)
}

/// Connect to the server and list its tools.
#[tauri::command]
pub async fn app_test(state: State<'_, AppState>, app_id: String) -> ApiResult<AppConnectionView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.app_test(&actor, &app_id).await?)
}

#[tauri::command]
pub async fn app_accept_tools(
    state: State<'_, AppState>,
    app_id: String,
) -> ApiResult<AppConnectionView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.app_accept_tools(&actor, &app_id).await?)
}

/// Remove the server and delete its credentials.
#[tauri::command]
pub async fn app_disconnect(state: State<'_, AppState>, app_id: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.app_disconnect(&actor, &app_id).await?)
}

/// What stops working when this GitHub account is disconnected.
#[tauri::command]
pub async fn github_account_use(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<GithubUse> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_account_use(&actor, account_id).await?)
}

/// The employees' GitHub tools use this account's token from now on.
#[tauri::command]
pub async fn github_tools_use_account(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<AppConnectionView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .github_tools_use_account(&actor, account_id)
        .await?)
}
