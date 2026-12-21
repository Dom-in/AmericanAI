//! Watching CI and review comments on agents' pull requests (aai-ciwatch).
//! Read-only on GitHub: no command here re-runs a workflow or comments.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::repos::ci::{CommentSettings, PrCiStatus, PrCommentStatus, WatchSettings};
use tauri::State;

/// CI state of every watched PR of the repository.
#[tauri::command]
pub async fn ci_watch_status(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<PrCiStatus>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .ci_watch_status(&repository_id)
        .await?)
}

/// One PR; `None` when it is not watched.
#[tauri::command]
pub async fn ci_watch_pr_status(
    state: State<'_, AppState>,
    repository_id: String,
    pr_number: u64,
) -> ApiResult<Option<PrCiStatus>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .ci_watch_pr_status(&repository_id, pr_number)
        .await?)
}

#[tauri::command]
pub async fn ci_watch_settings_get(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<WatchSettings> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .ci_watch_settings(&repository_id)
        .await?)
}

/// Owner only; audited. Returns the settings as saved.
#[tauri::command]
pub async fn ci_watch_settings_set(
    state: State<'_, AppState>,
    repository_id: String,
    settings: WatchSettings,
) -> ApiResult<WatchSettings> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .ci_watch_settings_set(&actor, &repository_id, settings)
        .await?)
}

/// Where tasks from review comments stand on each open PR.
#[tauri::command]
pub async fn pr_comments_status(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<PrCommentStatus>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .pr_comments_status(&actor, &repository_id)
        .await?)
}

#[tauri::command]
pub async fn pr_comments_settings_get(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<CommentSettings> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .pr_comments_settings(&actor, &repository_id)
        .await?)
}

/// Owner only; audited. Returns the settings as saved.
#[tauri::command]
pub async fn pr_comments_settings_set(
    state: State<'_, AppState>,
    repository_id: String,
    settings: CommentSettings,
) -> ApiResult<CommentSettings> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .pr_comments_settings_set(&actor, &repository_id, settings)
        .await?)
}
