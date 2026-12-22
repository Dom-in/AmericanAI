//! Git accounts and connecting repositories (aai-git).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::repos::{
    ConnectRepositoryInput, ConnectedRepository, ForgejoConnection, ForgejoTokensFor,
    GithubConnection, GithubPage, GuideFor, PullRequestGuide, PullRequestView, RepoFinishChoice,
    RepositoryAssignment, RepositoryForgotten,
};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_git::service::AccountAccess;
use aai_git::{GitAccount, GitAccountId, ProposalId, RepositoryId};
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

/// Connect a Forgejo account on the server at `address` (or give a connected
/// one a new token with `replace`). `token` goes only to that server and the
/// OS credential store, and is in no answer. Checking, listing repositories
/// and disconnecting use the `github_*` account commands, which serve any
/// git account.
#[tauri::command]
pub async fn forgejo_connect(
    state: State<'_, AppState>,
    address: Option<String>,
    token: String,
    replace: Option<GitAccountId>,
) -> ApiResult<ForgejoConnection> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .connect_forgejo(&actor, address.as_deref(), &token, replace)
        .await?)
}

/// Open a Forgejo server's own token page (https only, or this computer).
#[tauri::command]
pub async fn forgejo_open_tokens(
    state: State<'_, AppState>,
    of: ForgejoTokensFor,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.open_forgejo_tokens(&actor, of).await?)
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

/// What happens with finished work, per repository the person may see.
#[tauri::command]
pub async fn repo_finish_choices(state: State<'_, AppState>) -> ApiResult<Vec<RepoFinishChoice>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_finish_choices(&actor).await?)
}

/// Whether AmericanAI opens a repository's pull requests by itself: the
/// owner's standing permission, given and taken back here. Audited.
#[tauri::command]
pub async fn repo_finish_choice_set(
    state: State<'_, AppState>,
    repository_id: String,
    opens_itself: bool,
) -> ApiResult<RepoFinishChoice> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_set_finish_choice(&actor, &repository_id, opens_itself)
        .await?)
}

/// The checklist from "connect GitHub" to the first pull request, read from
/// the app each time. Without a repository it follows the newest one that
/// has no pull request yet; `another` starts at connecting one more.
#[tauri::command]
pub async fn pull_request_guide(
    state: State<'_, AppState>,
    repository_id: Option<RepositoryId>,
    another: Option<bool>,
) -> ApiResult<PullRequestGuide> {
    let actor = state.owner.current().await?.actor();
    let about = match repository_id {
        _ if another == Some(true) => GuideFor::Another,
        Some(id) => GuideFor::Repository(id),
        None => GuideFor::Latest,
    };
    Ok(state.core.pull_request_guide(&actor, about).await?)
}

/// Pull requests prepared for a task.
#[tauri::command]
pub async fn task_pull_requests(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<Vec<PullRequestView>> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .task_pull_requests(task_id)
        .await?)
}

/// Pull requests prepared in a repository, newest first.
#[tauri::command]
pub async fn repo_pull_requests(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<PullRequestView>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_pull_requests(&repository_id)
        .await?)
}

/// "Open pull request": pushes the task's branch and opens (or updates) it.
/// `commit` is the one on the screen; newer work is refused.
#[tauri::command]
pub async fn pull_request_open(
    state: State<'_, AppState>,
    proposal_id: ProposalId,
    commit: String,
) -> ApiResult<PullRequestView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .pull_request_open(&actor, proposal_id, &commit)
        .await?)
}

/// Remove a repository from the app; its folder and its host are not touched.
/// Nothing changes while work in it is unfinished; the answer names that work.
#[tauri::command]
pub async fn git_repository_forget(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<RepositoryForgotten> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repository_forget(&actor, repository_id).await?)
}

/// The system's folder dialog, for where a repository is downloaded to. The
/// choice is only checked and used once it comes back with
/// [`git_connect_repository`] or [`git_repository_download`].
#[tauri::command]
pub async fn git_repository_pick_folder(
    state: State<'_, AppState>,
    window: tauri::Window,
) -> ApiResult<Option<std::path::PathBuf>> {
    state.app_action(Action::SettingsChange).await?;
    crate::save_dialog::pick_folder(&window).await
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
