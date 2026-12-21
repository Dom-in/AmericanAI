//! Earlier approved versions of a skill package. Reading is open to the
//! webview; restoring one is the signed-in person's decision, authorised and
//! audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::extensions::skill_versions::ApprovedVersion;
use aai_app::extensions::skills::{SkillPackage, SkillPermissions};
use tauri::State;

/// The approved versions of a package, most recently approved first.
#[tauri::command]
pub async fn skill_versions(
    state: State<'_, AppState>,
    package_id: String,
) -> ApiResult<Vec<ApprovedVersion>> {
    Ok(state.signed_in().await?.skill_versions(&package_id).await?)
}

/// Make an earlier approved version the installed one again, with the
/// permissions it had. `content_hash` and `granted` are what was shown.
#[tauri::command]
pub async fn skill_version_restore(
    state: State<'_, AppState>,
    package_id: String,
    version: String,
    content_hash: String,
    granted: SkillPermissions,
) -> ApiResult<SkillPackage> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_version_restore(&actor, &package_id, &version, &content_hash, granted)
        .await?)
}
