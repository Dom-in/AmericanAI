//! The file library: what a company's employees made, and a read-only look at
//! one text file. `AppCore` authorises both for the signed-in user.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::file_library::{FileLibraryPage, FileLibraryQuery, FilePreview};
use aai_core::id::CompanyId;
use tauri::State;

/// One page of files, newest first.
#[tauri::command]
pub async fn file_library_list(
    state: State<'_, AppState>,
    query: FileLibraryQuery,
) -> ApiResult<FileLibraryPage> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.file_library(&actor, query).await?)
}

/// The start of one listed file, as it is on disk now.
#[tauri::command]
pub async fn file_library_preview(
    state: State<'_, AppState>,
    company_id: CompanyId,
    file_id: i64,
) -> ApiResult<FilePreview> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .file_library_preview(&actor, company_id, file_id)
        .await?)
}
