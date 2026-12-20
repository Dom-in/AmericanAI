//! Signing in to remote MCP servers with the browser, as the signed-in
//! session (see `aai_app::extensions::mcp_sign_in`). No token crosses this
//! border.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::extensions::mcp_sign_in::{
    AnswerPage, McpServerId, OwnClient, SignInPlan, SignInStatus, SignOutReport, open_in_browser,
};
use serde::Deserialize;
use tauri::State;

/// The text the browser tab ends with, in the owner's language.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageText {
    title: String,
    text: String,
}

/// Who signs people in to this server, and what it will be asked for.
#[tauri::command]
pub async fn mcp_sign_in_plan(
    state: State<'_, AppState>,
    id: McpServerId,
) -> ApiResult<SignInPlan> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_sign_in_plan(&actor, id).await?)
}

/// Open the sign-in page and wait until the owner is done there.
#[tauri::command]
pub async fn mcp_sign_in(
    state: State<'_, AppState>,
    id: McpServerId,
    issuer: String,
    page_host: String,
    own_client: Option<OwnClient>,
    page: PageText,
) -> ApiResult<SignInStatus> {
    let actor = state.owner.current().await?.actor();
    let page = AnswerPage {
        title: page.title,
        text: page.text,
    };
    Ok(state
        .core
        .mcp_sign_in(
            &actor,
            id,
            issuer,
            page_host,
            own_client,
            page,
            &open_in_browser,
        )
        .await?)
}

#[tauri::command]
pub async fn mcp_sign_in_cancel(state: State<'_, AppState>, id: McpServerId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_sign_in_cancel(&actor, id).await?)
}

#[tauri::command]
pub async fn mcp_sign_out(
    state: State<'_, AppState>,
    id: McpServerId,
) -> ApiResult<Option<SignOutReport>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_sign_out(&actor, id).await?)
}
