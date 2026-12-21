//! Updates posted to Discord channels. Reading needs a user who covers every
//! company; every
//! change is made as the signed-in session and authorised and audited by
//! `AppCore` (see `aai_app::update_posts`). The webhook address passes
//! through here once, on its way to the credential store; nothing returns it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::update_posts::{UpdatePostId, UpdatePostInput, UpdatePostView};
use aai_git::RepositoryId;
use tauri::State;

#[tauri::command]
pub async fn update_posts_list(state: State<'_, AppState>) -> ApiResult<Vec<UpdatePostView>> {
    // The channels cover every company's repositories.
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .update_posts()?
        .list()
        .await?)
}

/// Connect a channel, switched off. Asks Discord and GitHub; posts nothing.
#[tauri::command]
pub async fn update_post_create(
    state: State<'_, AppState>,
    input: UpdatePostInput,
) -> ApiResult<UpdatePostView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.update_posts()?.create(&actor, input).await?)
}

#[tauri::command]
pub async fn update_post_update(
    state: State<'_, AppState>,
    id: UpdatePostId,
    input: UpdatePostInput,
) -> ApiResult<UpdatePostView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.update_posts()?.update(&actor, id, input).await?)
}

#[tauri::command]
pub async fn update_post_set_enabled(
    state: State<'_, AppState>,
    id: UpdatePostId,
    enabled: bool,
) -> ApiResult<UpdatePostView> {
    let actor = state.owner.current().await?.actor();
    let posts = state.core.update_posts()?;
    Ok(posts.set_enabled(&actor, id, enabled).await?)
}

/// Delete the connection and its address.
#[tauri::command]
pub async fn update_post_remove(state: State<'_, AppState>, id: UpdatePostId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.update_posts()?.remove(&actor, id).await?)
}

/// Post one test message to the channel now.
#[tauri::command]
pub async fn update_post_test(
    state: State<'_, AppState>,
    id: UpdatePostId,
) -> ApiResult<UpdatePostView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.update_posts()?.test(&actor, id).await?)
}

/// Whether GitHub says a repository is private.
#[tauri::command]
pub async fn update_post_repository_private(
    state: State<'_, AppState>,
    id: RepositoryId,
) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    let posts = state.core.update_posts()?;
    Ok(posts.repository_is_private(&actor, id).await?)
}
