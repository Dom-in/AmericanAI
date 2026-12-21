//! The owner's go-ahead for analysis work on a task: pick files, see what
//! was picked, allow it, withdraw it. The files are chosen in the system
//! dialog, opened from here; the webview gets names and sizes, never paths,
//! and cannot name a file itself.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_app::jobs::AnalysisGoAhead;
use aai_core::CoreError;
use aai_core::id::{CompanyId, TaskId};
use aai_jobs::{AnalysisAuthorisation, AnalysisPurpose};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use tauri::{State, Window};
use tauri_plugin_dialog::DialogExt;

/// One picked file, for the screen.
#[derive(Debug, Clone, Serialize)]
pub struct PickedFile {
    pub name: String,
    pub bytes: u64,
}

#[tauri::command]
pub async fn analysis_go_ahead(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<AnalysisGoAhead> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .analysis_go_ahead(task_id)
        .await?)
}

/// Choose files in the system dialog. Nothing is copied or allowed yet.
/// `None` when the person cancels; an earlier choice then stays.
#[tauri::command]
pub async fn analysis_files_pick(
    window: Window,
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<Option<Vec<PickedFile>>> {
    state.reading(Readable::Task(task_id)).await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .pick_files(move |picked| {
            // The receiver only goes away if the command was dropped.
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        ApiError::from(CoreError::Internal(
            "the file dialog closed without an answer".into(),
        ))
    })?;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let paths: Vec<PathBuf> = picked
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .collect();
    let shown = paths
        .iter()
        .map(|p| PickedFile {
            name: p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            bytes: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
        })
        .collect();
    state.analysis_picks.lock().await.insert(task_id, paths);
    Ok(Some(shown))
}

/// Allow the picked files for this task.
#[tauri::command]
pub async fn analysis_files_allow(
    state: State<'_, AppState>,
    company_id: CompanyId,
    task_id: TaskId,
    purpose: AnalysisPurpose,
    statement: String,
    rights_confirmed: bool,
) -> ApiResult<AnalysisAuthorisation> {
    let actor = state.owner.current().await?.actor();
    let picked = state
        .analysis_picks
        .lock()
        .await
        .get(&task_id)
        .cloned()
        .unwrap_or_default();
    let auth = state
        .core
        .allow_analysis_files(
            &actor,
            company_id,
            task_id,
            purpose,
            &statement,
            picked,
            rights_confirmed,
        )
        .await?;
    state.analysis_picks.lock().await.remove(&task_id);
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("analysis_authorisation.record", "task")
                .id(task_id)
                .company(company_id)
                .details(json!({
                    "purpose": purpose,
                    "statement": auth.statement,
                    "files": auth.files,
                })),
        )
        .await;
    Ok(auth)
}

/// Withdraw the go-ahead; the copies made for it are deleted.
#[tauri::command]
pub async fn analysis_files_withdraw(
    state: State<'_, AppState>,
    company_id: CompanyId,
    task_id: TaskId,
) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    let revoked = state
        .core
        .withdraw_analysis_files(&actor, company_id, task_id)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("analysis_authorisation.revoke", "task")
                .id(task_id)
                .company(company_id)
                .details(json!({ "revoked": revoked })),
        )
        .await;
    Ok(revoked)
}
