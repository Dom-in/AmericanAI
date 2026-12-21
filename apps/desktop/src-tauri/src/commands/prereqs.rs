//! The missing-tool popup (aai-projectkit install via
//! `aai_app::project_setup`). Download is the owner's explicit, audited
//! approval of one exact install command; nothing installs by itself.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::project_setup::install::MissingPrereqView;
use aai_app::project_setup::{Assignee, AssigneeOption, InstallRequest, InstallStatus};
use chrono::{DateTime, Utc};
use tauri::State;

#[tauri::command]
pub async fn prereqs_list_missing(state: State<'_, AppState>) -> ApiResult<Vec<MissingPrereqView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.prereqs_list_missing_for(&actor).await?)
}

#[tauri::command]
pub async fn prereqs_request_install(
    state: State<'_, AppState>,
    prereq_id: String,
    assignee: Assignee,
    accept_licence: bool,
) -> ApiResult<InstallRequest> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .prereqs_request_install(&actor, &prereq_id, assignee, accept_licence)
        .await?)
}

#[tauri::command]
pub async fn prereqs_install_status(
    state: State<'_, AppState>,
    request_id: String,
) -> ApiResult<InstallStatus> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .prereqs_install_status_for(&actor, &request_id)
        .await?)
}

#[tauri::command]
pub async fn prereqs_cancel_install(
    state: State<'_, AppState>,
    request_id: String,
) -> ApiResult<InstallStatus> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .prereqs_cancel_install(&actor, &request_id)
        .await?)
}

#[tauri::command]
pub async fn prereqs_dismiss(
    state: State<'_, AppState>,
    prereq_id: String,
    until: DateTime<Utc>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .prereqs_dismiss(&actor, &prereq_id, until)
        .await?)
}

#[tauri::command]
pub async fn prereqs_list_assignees(
    state: State<'_, AppState>,
    prereq_id: String,
) -> ApiResult<Vec<AssigneeOption>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .prereqs_list_assignees(&actor, &prereq_id)
        .await?)
}

/// Opens the publisher's official download page. Takes an id, never a URL.
#[tauri::command]
pub async fn prereqs_open_download_page(
    state: State<'_, AppState>,
    prereq_id: String,
) -> ApiResult<()> {
    // Only a signed-in person opens pages from the popup.
    state.signed_in().await?;
    Ok(state.core.prereqs_open_download_page(&prereq_id)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The popup's `Assignee` and "Remind me later" time parse as sent.
    #[test]
    fn popup_arguments_parse() {
        let boss: Assignee = serde_json::from_str(r#"{"kind":"boss"}"#).unwrap();
        assert_eq!(boss, Assignee::Boss);
        let id = aai_core::id::EmployeeId::new();
        let e: Assignee =
            serde_json::from_value(serde_json::json!({"kind":"employee","employee_id": id}))
                .unwrap();
        assert_eq!(e, Assignee::Employee { employee_id: id });
        let until: DateTime<Utc> = serde_json::from_str(r#""2026-12-19T10:00:00.000Z""#).unwrap();
        assert_eq!(until.to_rfc3339(), "2026-12-19T10:00:00+00:00");
    }
}
