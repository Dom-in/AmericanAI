//! AmericanAI desktop shell.
//!
//! Composition only: open [`aai_app::AppCore`] in the app data directory, start
//! logging, forward bus events to the webview and register the command set.
//! Behaviour lives in the `aai-*` crates.

mod commands;
mod error;
mod events;
mod logging;
mod state;

use aai_app::AppCore;
use state::AppState;
use std::path::PathBuf;
use tauri::Manager;

/// Overrides the data directory (development and automated checks).
const DATA_DIR_ENV: &str = "AMERICANAI_DATA_DIR";

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = match std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => app.path().app_data_dir()?,
    };
    std::fs::create_dir_all(&data_dir)?;
    let log_dir = data_dir.join("logs");
    let log_guard = logging::init(&log_dir)?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %data_dir.display(), "starting AmericanAI");

    let core = tauri::async_runtime::block_on(AppCore::open(&data_dir)).map_err(|e| {
        tracing::error!(error = %e, "could not open the application database");
        e
    })?;
    if core.is_stopped() {
        tracing::warn!("emergency stop is engaged from a previous session; model activity stays halted until it is released");
    }
    events::forward(app.handle().clone(), &core.bus);
    app.manage(log_guard);
    app.manage(AppState { core, data_dir, log_dir });
    tracing::info!("backend initialised");
    Ok(())
}

pub fn run() {
    let result = tauri::Builder::default()
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::accounts::provider_catalog,
            commands::accounts::accounts_list,
            commands::accounts::account_add,
            commands::accounts::account_update,
            commands::accounts::account_remove,
            commands::accounts::account_reset_health,
            commands::models::models_discover,
            commands::models::models_list,
            commands::models::model_add_manual,
            commands::models::model_set_overrides,
            commands::models::local_probe,
            commands::models::local_probe_all,
            commands::chat::conversations_list,
            commands::chat::conversation_create,
            commands::chat::conversation_get,
            commands::chat::conversation_rename,
            commands::chat::conversation_set_model,
            commands::chat::conversation_delete,
            commands::chat::chat_send,
            commands::chat::chat_cancel,
            commands::usage::usage_summary,
            commands::usage::usage_breakdown,
            commands::usage::usage_timeseries,
            commands::activity::activity_list,
            commands::settings::settings_get,
            commands::settings::settings_set,
            commands::system::emergency_stop_get,
            commands::system::emergency_stop_set,
            commands::system::system_info,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!(error = %e, "AmericanAI stopped with an error");
        eprintln!("AmericanAI could not start: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    /// The handler list above, `commands.list` and the capability file must agree,
    /// or a command is either uncallable or unintentionally ungoverned.
    #[test]
    fn command_list_capability_and_handler_agree() {
        let listed: Vec<&str> = include_str!("../commands.list").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        let capability: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<String> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| !p.starts_with("core:"))
            .map(|p| p.trim_start_matches("allow-").replace('-', "_"))
            .collect();
        assert_eq!(granted, listed, "capabilities/default.json must grant exactly the commands in commands.list");

        let handler = include_str!("lib.rs");
        for cmd in &listed {
            assert!(handler.contains(&format!("::{cmd},")), "{cmd} is listed but not registered in generate_handler!");
        }
        let registered = handler.lines().filter(|l| l.trim_start().starts_with("commands::") && l.trim_end().ends_with(',')).count();
        assert_eq!(registered, listed.len(), "every registered command must be in commands.list");
    }

    #[test]
    fn capability_grants_no_shell_fs_or_http_access() {
        let raw = include_str!("../capabilities/default.json");
        for forbidden in ["shell:", "fs:", "http:", "dialog:", "process:", "core:default", "core:webview:allow-create"] {
            assert!(!raw.contains(forbidden), "capability must not grant {forbidden}");
        }
    }
}
