//! "Save as…" for a conversation or a task (aai-app save_as.rs).
//!
//! The file is built from what the signed-in person may read, before any
//! dialog opens: a refusal shows no dialog. The person then picks the place
//! in the system dialog ([`crate::save_dialog`]); the webview passes no path.
//! Every save is recorded in the audit trail, without the path.

use crate::error::ApiResult;
use crate::save_dialog::{self, SavedFile};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_app::save_as::{SaveFile, SaveFormat, SaveLabels, Transcript, render};
use aai_core::id::{EmployeeId, TaskId};
use aai_security::Actor;
use serde_json::json;
use tauri::{State, Window};

/// Save the signed-in person's conversation with an employee.
#[tauri::command]
pub async fn save_as_conversation(
    window: Window,
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    format: SaveFormat,
    labels: SaveLabels,
    offset_minutes: i32,
) -> ApiResult<Option<SavedFile>> {
    let actor = state.owner.current().await?.actor();
    let transcript = state
        .core
        .conversation_transcript(&actor, employee_id, &labels)
        .await?;
    let record = ChangeRecord::new("conversation_saved", "employee").id(employee_id);
    write(
        &window,
        &state,
        &actor,
        &transcript,
        record,
        format,
        &labels,
        offset_minutes,
    )
    .await
}

/// Save a task with its steps, result, changed files and recorded cost.
#[tauri::command]
pub async fn save_as_task(
    window: Window,
    state: State<'_, AppState>,
    task_id: TaskId,
    format: SaveFormat,
    labels: SaveLabels,
    offset_minutes: i32,
) -> ApiResult<Option<SavedFile>> {
    let actor = state.owner.current().await?.actor();
    let transcript = state.core.task_transcript(&actor, task_id, &labels).await?;
    let record = ChangeRecord::new("task_saved", "task").id(task_id);
    write(
        &window,
        &state,
        &actor,
        &transcript,
        record,
        format,
        &labels,
        offset_minutes,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn write(
    window: &Window,
    state: &AppState,
    actor: &Actor,
    transcript: &Transcript,
    record: ChangeRecord,
    format: SaveFormat,
    labels: &SaveLabels,
    offset_minutes: i32,
) -> ApiResult<Option<SavedFile>> {
    let SaveFile {
        suggested_name,
        contents,
    } = render(
        transcript,
        labels,
        format,
        chrono::Utc::now(),
        offset_minutes,
    )?;
    let filter = match format {
        SaveFormat::Markdown => ("Markdown", "md"),
        SaveFormat::Html => ("HTML", "html"),
    };
    let saved = save_dialog::save(window, &suggested_name, filter, contents).await?;
    if saved.is_some() {
        let record = record
            .company(transcript.company_id)
            .details(json!({ "format": format }));
        state.core.record_change(actor, record).await;
    }
    Ok(saved)
}
