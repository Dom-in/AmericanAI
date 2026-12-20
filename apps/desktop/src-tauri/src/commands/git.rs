//! Git accounts and connecting repositories (aai-git).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::repos::{ConnectRepositoryInput, ConnectedRepository};
use aai_git::GitAccount;
use tauri::State;

/// The git accounts the owner connected. Tokens are never returned.
#[tauri::command]
pub async fn git_accounts_list(state: State<'_, AppState>) -> ApiResult<Vec<GitAccount>> {
    Ok(state.core.git.list_accounts().await?)
}

/// Verify access, clone into the chosen folder and connect with the default
/// policy and templates; a template that names the repository (for example
/// `Vonsek/AmericasM`) sets its work branch and branch pattern.
#[tauri::command]
pub async fn git_connect_repository(
    state: State<'_, AppState>,
    input: ConnectRepositoryInput,
) -> ApiResult<ConnectedRepository> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.connect_repository(&actor, input).await?)
}
