//! Cost, performance and workforce reports, computed from recorded data.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::{BuiltReport, ReportRequest};
use tauri::State;

#[tauri::command]
pub async fn report_build(
    state: State<'_, AppState>,
    request: ReportRequest,
) -> ApiResult<BuiltReport> {
    Ok(state.core.report_build(&request).await?)
}
