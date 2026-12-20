//! A company's handbook: the owner's standing instructions for every
//! employee. Reading is open to the webview; saving a version is the
//! signed-in owner's decision, authorised and audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::handbook::{CompanyHandbook, HandbookSave, HandbookVersion};
use aai_core::id::CompanyId;
use tauri::State;

/// Every version of the company's handbook, newest first, and the limits.
#[tauri::command]
pub async fn company_handbook(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyHandbook> {
    Ok(state.core.company_handbook(company_id).await?)
}

/// Save a new version (restoring an old one is saving its text again).
#[tauri::command]
pub async fn company_handbook_save(
    state: State<'_, AppState>,
    company_id: CompanyId,
    save: HandbookSave,
) -> ApiResult<HandbookVersion> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .company_handbook_save(&actor, company_id, save)
        .await?)
}
