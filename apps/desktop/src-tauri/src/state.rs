use aai_app::AppCore;
use std::path::PathBuf;

/// Everything commands need. Managed by Tauri; one per process.
pub struct AppState {
    pub core: AppCore,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
}
