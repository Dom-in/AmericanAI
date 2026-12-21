//! The system "Save as" and "Choose folder" dialogs, opened from Rust.
//!
//! The webview has no dialog or file-system access (capabilities/default.json
//! grants none of the dialog plugin's permissions). A command that saves a
//! file builds its contents first, then calls [`save`]: the person picks the
//! place in the system dialog and only that path is written. The webview never
//! passes a path.

use crate::error::{ApiError, ApiResult};
use aai_core::CoreError;
use std::path::PathBuf;
use tauri::Window;
use tauri_plugin_dialog::{DialogExt, FilePath};

/// What was written, for the screen: the file name only.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SavedFile {
    pub name: String,
}

/// Ask where to save `contents` (suggesting `suggested_name`, offering only
/// files of `filter`), then write it there. `None` when the person cancels.
pub async fn save(
    window: &Window,
    suggested_name: &str,
    filter: (&str, &str),
    contents: String,
) -> ApiResult<Option<SavedFile>> {
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<FilePath>>();
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_file_name(suggested_name)
        .add_filter(filter.0, &[filter.1])
        .save_file(move |picked| {
            // The receiver only goes away if the command was dropped.
            let _ = tx.send(picked);
        });
    let picked = rx
        .await
        .map_err(|_| internal("the save dialog closed without an answer"))?;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path: PathBuf = picked
        .into_path()
        .map_err(|e| internal(&format!("the chosen place is not a file path: {e}")))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || std::fs::write(&path, contents))
        .await
        .map_err(|e| internal(&format!("saving stopped: {e}")))?
        .map_err(|e| {
            ApiError::from(CoreError::Invalid(format!("could not write the file: {e}")))
        })?;
    Ok(Some(SavedFile { name }))
}

/// Ask for a folder. `None` when the person cancels. Only the path is given
/// back; nothing is read or written there.
pub async fn pick_folder(window: &Window) -> ApiResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<FilePath>>();
    let dialog = window.dialog().file().set_parent(window);
    dialog.pick_folder(move |picked| {
        // The receiver only goes away if the command was dropped.
        let _ = tx.send(picked);
    });
    let picked = rx
        .await
        .map_err(|_| internal("the folder dialog closed without an answer"))?;
    picked
        .map(FilePath::into_path)
        .transpose()
        .map_err(|e| internal(&format!("the chosen place is not a folder: {e}")))
}

fn internal(message: &str) -> ApiError {
    ApiError::from(CoreError::Internal(message.to_string()))
}
