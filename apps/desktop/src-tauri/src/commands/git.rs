//! Git accounts and connecting repositories (aai-git).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::repos::{
    ConnectRepositoryInput, ConnectedRepository, GithubConnection, GithubPage, RepositoryAssignment,
};
use aai_core::id::{CompanyId, ProjectId};
use aai_git::service::AccountAccess;
use aai_git::{GitAccount, GitAccountId, RepositoryId};
use aai_security::Action;
use tauri::State;

/// The git accounts the owner connected. Tokens are never returned.
#[tauri::command]
pub async fn git_accounts_list(state: State<'_, AppState>) -> ApiResult<Vec<GitAccount>> {
    Ok(state
        .app_action(Action::AccountView)
        .await?
        .git
        .list_accounts()
        .await?)
}

/// `token` goes straight to the OS credential store once GitHub accepted it,
/// and is in no answer. `replace` swaps the token of a connected account.
#[tauri::command]
pub async fn github_connect(
    state: State<'_, AppState>,
    token: String,
    replace: Option<GitAccountId>,
) -> ApiResult<GithubConnection> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.connect_github(&actor, &token, replace).await?)
}

/// What the last check of the stored token found; GitHub is not asked.
#[tauri::command]
pub async fn github_saved_access(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<Option<AccountAccess>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_saved_access(&actor, account_id).await?)
}

/// Names of the repositories the account reaches, to pick one from.
#[tauri::command]
pub async fn github_repositories(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<Vec<String>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_repositories(&actor, account_id).await?)
}

/// What the stored token reaches and may do, asked from GitHub now.
#[tauri::command]
pub async fn github_access(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<AccountAccess> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_access(&actor, account_id).await?)
}

/// Delete the stored token and the account. Revoking it is done on GitHub.
#[tauri::command]
pub async fn github_disconnect(
    state: State<'_, AppState>,
    account_id: GitAccountId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.disconnect_github(&actor, account_id).await?)
}

/// Open one of GitHub's token pages. Takes a page id, never a URL.
#[tauri::command]
pub async fn github_open_page(state: State<'_, AppState>, page: GithubPage) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.open_github_page(&actor, page).await?)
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

/// Download a connected repository that has no copy on this computer.
#[tauri::command]
pub async fn git_repository_download(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    folder: std::path::PathBuf,
) -> ApiResult<ConnectedRepository> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repository_download(&actor, repository_id, folder)
        .await?)
}

/// Give a repository to a company and, optionally, one of its projects.
/// Nothing changes while another company's work in it is unfinished; the
/// answer names that work.
#[tauri::command]
pub async fn git_repository_assign(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    company_id: CompanyId,
    project_id: Option<ProjectId>,
) -> ApiResult<RepositoryAssignment> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repository_assign(&actor, repository_id, company_id, project_id)
        .await?)
}
