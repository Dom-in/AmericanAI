//! Repository actions: the owner's approved setup script and commands.
//! Every command acts as the signed-in person; `AppCore` authorises and
//! audits, and runs go through the shell guard (`aai_app::repo_actions`).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::repo_actions::{
    ApprovedRepoAction, RepoActionCheck, RepoActionDraft, RepoActionId, RepoActionRun,
    RepoActionsView,
};
use aai_core::id::TaskId;
use aai_git::RepositoryId;
use tauri::State;

/// The actions, their recent runs and the folders they can run in.
#[tauri::command]
pub async fn repo_actions(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<RepoActionsView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_actions(&actor, repository_id).await?)
}

/// What approving this text would cover. Stores nothing.
#[tauri::command]
pub async fn repo_action_check(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    draft: RepoActionDraft,
) -> ApiResult<RepoActionCheck> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_action_check(&actor, repository_id, draft)
        .await?)
}

/// Approve the text whose hash the check returned.
#[tauri::command]
pub async fn repo_action_approve(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    draft: RepoActionDraft,
    sha256: String,
    replaces: Option<RepoActionId>,
) -> ApiResult<ApprovedRepoAction> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_action_approve(&actor, repository_id, draft, &sha256, replaces)
        .await?)
}

#[tauri::command]
pub async fn repo_action_remove(
    state: State<'_, AppState>,
    action_id: RepoActionId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_action_remove(&actor, action_id).await?)
}

/// Start an approved action; `task_id` runs it in that task's work folder.
#[tauri::command]
pub async fn repo_action_run(
    state: State<'_, AppState>,
    action_id: RepoActionId,
    sha256: String,
    task_id: Option<TaskId>,
    confirmed_files: Vec<String>,
) -> ApiResult<RepoActionRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_action_run(&actor, action_id, &sha256, task_id, &confirmed_files)
        .await?)
}

/// One run with its output so far.
#[tauri::command]
pub async fn repo_action_run_get(
    state: State<'_, AppState>,
    run_id: RepoActionId,
) -> ApiResult<RepoActionRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_action_run_get(&actor, run_id).await?)
}

#[tauri::command]
pub async fn repo_action_run_stop(
    state: State<'_, AppState>,
    run_id: RepoActionId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_action_run_stop(&actor, run_id).await?)
}

/// Record a good run as proof for one acceptance criterion of its task.
#[tauri::command]
pub async fn repo_action_use_as_proof(
    state: State<'_, AppState>,
    run_id: RepoActionId,
    criterion: u32,
) -> ApiResult<RepoActionRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_action_use_as_proof(&actor, run_id, criterion)
        .await?)
}
