//! The Skills marketplace. Reading is open to the webview; every change is
//! made as the signed-in session and authorised and audited by `AppCore`
//! (see `aai_app::extensions::skill_market`). Approving a fetched package
//! stays on `skill_approve`, after the owner has reviewed it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::extensions::skill_market::{MarketAdd, SuggestedSource};
use aai_app::extensions::skill_official::{SkillPlacement, SkillTarget};
use aai_skills::{Marketplace, RefreshReport, Source, SourceId, SourceKind};
use tauri::State;

#[tauri::command]
pub async fn skill_marketplace(state: State<'_, AppState>) -> ApiResult<Marketplace> {
    Ok(state.signed_in().await?.skill_marketplace().await?)
}

#[tauri::command]
pub async fn skill_suggested_sources(
    state: State<'_, AppState>,
) -> ApiResult<Vec<SuggestedSource>> {
    Ok(state.signed_in().await?.skill_suggested_sources())
}

#[tauri::command]
pub async fn skill_source_add(
    state: State<'_, AppState>,
    name: String,
    kind: SourceKind,
    location: String,
) -> ApiResult<Source> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_source_add(&actor, &name, kind, &location)
        .await?)
}

#[tauri::command]
pub async fn skill_source_remove(state: State<'_, AppState>, id: SourceId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_source_remove(&actor, id).await?)
}

#[tauri::command]
pub async fn skill_source_set_enabled(
    state: State<'_, AppState>,
    id: SourceId,
    enabled: bool,
) -> ApiResult<Source> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_source_set_enabled(&actor, id, enabled)
        .await?)
}

/// Ask a source what it offers. Lists only; installs nothing.
#[tauri::command]
pub async fn skill_source_refresh(
    state: State<'_, AppState>,
    id: SourceId,
) -> ApiResult<RefreshReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_source_refresh(&actor, id).await?)
}

/// Built-in: switch it on for everyone. An official skill or a source's package:
/// fetch it into review.
#[tauri::command]
pub async fn skill_market_add(state: State<'_, AppState>, key: String) -> ApiResult<MarketAdd> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_market_add(&actor, &key).await?)
}

#[tauri::command]
pub async fn skill_market_remove_builtin(
    state: State<'_, AppState>,
    skill: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_market_remove_builtin(&actor, &skill)
        .await?)
}

/// Switch on every built-in skill (the AmericanAI Essentials pack).
#[tauri::command]
pub async fn skill_essentials_add(state: State<'_, AppState>) -> ApiResult<Vec<String>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_essentials_add(&actor).await?)
}

/// Give a downloaded skill to everybody in a company, or to one employee.
#[tauri::command]
pub async fn skill_add_to(
    state: State<'_, AppState>,
    package_id: String,
    name: String,
    target: SkillTarget,
) -> ApiResult<Vec<SkillPlacement>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_add_to(&actor, &package_id, &name, target)
        .await?)
}

#[tauri::command]
pub async fn skill_remove_from(
    state: State<'_, AppState>,
    package_id: String,
    name: String,
    target: SkillTarget,
) -> ApiResult<Vec<SkillPlacement>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_remove_from(&actor, &package_id, &name, target)
        .await?)
}

/// Who has a skill, by company. Reads only.
#[tauri::command]
pub async fn skill_placements(
    state: State<'_, AppState>,
    package_id: String,
    name: String,
) -> ApiResult<Vec<SkillPlacement>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_placements(&actor, &package_id, &name)
        .await?)
}

/// Take an official skill away from everybody and delete the download.
#[tauri::command]
pub async fn skill_official_remove(state: State<'_, AppState>, skill: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_official_remove(&actor, &skill).await?)
}
