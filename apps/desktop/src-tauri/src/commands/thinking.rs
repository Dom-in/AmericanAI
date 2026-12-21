//! How hard a model thinks, per employee and per conversation (aai-app
//! `thinking`). Read and changed as the signed-in person; the core authorises,
//! audits employee changes and refuses levels the model is not known to have.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::thinking::{ThinkingScope, ThinkingView};
use aai_gateway::Effort;
use tauri::State;

/// The choice at `scope` and the levels its current model accepts.
#[tauri::command]
pub async fn thinking_get(
    state: State<'_, AppState>,
    scope: ThinkingScope,
) -> ApiResult<ThinkingView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.thinking_view(&actor, scope).await?)
}

/// Choose a level, or with `null` go back to the provider's own default.
#[tauri::command]
pub async fn thinking_set(
    state: State<'_, AppState>,
    scope: ThinkingScope,
    level: Option<Effort>,
) -> ApiResult<ThinkingView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.set_thinking_level(&actor, scope, level).await?)
}
