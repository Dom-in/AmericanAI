//! AmericanAI desktop shell.
//!
//! Composition only: open [`aai_app::AppCore`] in the app data directory, start
//! logging, forward bus events to the webview and register the command set.
//! Behaviour lives in the `aai-*` crates.

mod commands;
mod error;
mod events;
mod logging;
mod startup;
mod state;

use aai_app::AppCore;
use state::AppState;
use std::path::PathBuf;
use tauri::Manager;

/// Overrides the data directory (development and automated checks).
const DATA_DIR_ENV: &str = "AMERICANAI_DATA_DIR";

/// A JSON file of scripted mock answers (debug builds only; see `aai_app::mock_script_from_json`).
const MOCK_SCRIPT_ENV: &str = "AMERICANAI_MOCK_SCRIPT";
/// How often runs waiting for a model are checked against account health.
const RESOURCE_WATCH: std::time::Duration = std::time::Duration::from_secs(30);

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = match std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => app.path().app_data_dir()?,
    };
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        startup::fail(
            "The data folder could not be created.",
            &e.to_string(),
            &data_dir,
        );
    }
    let log_dir = data_dir.join("logs");
    let log_guard = logging::init(&log_dir)?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %data_dir.display(), "starting AmericanAI");

    let core = match tauri::async_runtime::block_on(AppCore::open(&data_dir)) {
        Ok(core) => core,
        Err(e) => {
            tracing::error!(error = %e, data_dir = %data_dir.display(), "could not open the application database");
            // Flush the log line before the process ends.
            drop(log_guard);
            startup::fail(
                "The application database could not be opened.",
                &e.to_string(),
                &data_dir,
            );
        }
    };
    if core.is_stopped() {
        tracing::warn!(
            "emergency stop is engaged from a previous session; model activity stays halted until it is released"
        );
    }
    events::forward(app.handle().clone(), &core.bus);
    events::forward_notifications(app.handle().clone(), &core.notifications);

    tauri::async_runtime::block_on(async {
        if cfg!(debug_assertions) {
            if let Some(path) = std::env::var_os(MOCK_SCRIPT_ENV).filter(|v| !v.is_empty()) {
                match std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| aai_app::mock_script_from_json(&t).map_err(|e| e.to_string()))
                {
                    Ok(steps) => {
                        tracing::warn!(
                            steps = steps.len(),
                            "mock accounts will answer from a script (development only)"
                        );
                        core.install_scripted_mock(steps).await;
                    }
                    Err(e) => tracing::error!(error = %e, "the mock script could not be loaded"),
                }
            }
        }
        // Runs that were mid-work when the application last stopped are
        // reconciled and continued; the events appear in the activity log.
        match core.recover_interrupted_work().await {
            Ok(report) => {
                for run in &report.interrupted {
                    tracing::warn!(run = %run.run_id, employee = %run.employee_name, resumed = run.resumed, reason = ?run.not_resumed_reason, "found an interrupted run");
                }
                tracing::info!(
                    interrupted = report.interrupted.len(),
                    readiness_changes = report.readiness_changes,
                    "startup recovery finished"
                );
            }
            Err(e) => {
                tracing::error!(error = %e, "startup recovery failed; interrupted runs were not resumed")
            }
        }
        core.spawn_resource_watch(RESOURCE_WATCH);
    });
    let owner = tauri::async_runtime::block_on(async {
        let owner = state::OwnerSession::start(&core).await;
        // Kept for the webview: a failed or incomplete trail is shown as a banner.
        core.verify_audit_trail().await;
        owner
    });

    app.manage(log_guard);
    app.manage(AppState {
        core,
        data_dir,
        log_dir,
        owner,
    });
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
            commands::companies::company_templates,
            commands::companies::company_template,
            commands::companies::companies_list,
            commands::companies::company_create,
            commands::companies::company_create_from_template,
            commands::companies::company_update,
            commands::companies::company_overview,
            commands::companies::org_view,
            commands::companies::department_create,
            commands::companies::employee_profile,
            commands::companies::employee_hire,
            commands::companies::employee_update,
            commands::companies::employee_set_status,
            commands::companies::employee_reinstate,
            commands::companies::employee_retire,
            commands::companies::employee_change_manager,
            commands::companies::employee_move_department,
            commands::tasks::tasks_list,
            commands::tasks::task_board,
            commands::tasks::task_get,
            commands::tasks::task_create,
            commands::tasks::task_update,
            commands::tasks::task_transition,
            commands::tasks::task_assign,
            commands::tasks::task_add_dependency,
            commands::tasks::task_remove_dependency,
            commands::tasks::task_move,
            commands::tasks::assignment_proposals,
            commands::work::work_start,
            commands::work::work_assign_and_start,
            commands::work::work_stop,
            commands::work::work_running,
            commands::work::work_counts,
            commands::work::work_resume_waiting,
            commands::work::work_dismiss_error,
            commands::work::agent_runs,
            commands::work::run_get,
            commands::work::briefing,
            commands::reviews::approvals_pending,
            commands::reviews::approvals_decided,
            commands::reviews::approval_approve,
            commands::reviews::approval_reject,
            commands::reviews::reviews_pending,
            commands::reviews::review_complete,
            commands::reviews::review_send_back,
            commands::projects::projects_list,
            commands::projects::project_get,
            commands::projects::project_create,
            commands::projects::project_update,
            commands::projects::project_set_status,
            commands::projects::project_milestone_create,
            commands::planning::planning_sessions,
            commands::planning::planning_session,
            commands::planning::plan_start,
            commands::planning::plan_revise,
            commands::planning::plan_retry,
            commands::planning::plan_approve,
            commands::planning::plan_reject,
            commands::audit::audit_list,
            commands::audit::audit_integrity,
            commands::audit::audit_verify,
            commands::notifications::notifications_list,
            commands::notifications::notifications_unread_count,
            commands::notifications::notification_mark_read,
            commands::notifications::notifications_mark_all_read,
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
        let listed: Vec<&str> = include_str!("../commands.list")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<String> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| !p.starts_with("core:"))
            .map(|p| p.trim_start_matches("allow-").replace('-', "_"))
            .collect();
        assert_eq!(
            granted, listed,
            "capabilities/default.json must grant exactly the commands in commands.list"
        );

        let handler = include_str!("lib.rs");
        for cmd in &listed {
            assert!(
                handler.contains(&format!("::{cmd},")),
                "{cmd} is listed but not registered in generate_handler!"
            );
        }
        let registered = handler
            .lines()
            .filter(|l| l.trim_start().starts_with("commands::") && l.trim_end().ends_with(','))
            .count();
        assert_eq!(
            registered,
            listed.len(),
            "every registered command must be in commands.list"
        );
    }

    /// `EVENT_KINDS` in the frontend's api.ts must list exactly the variants of
    /// `aai_core::EventKind`, in order, so a new backend event is never unknown to the UI.
    #[test]
    fn frontend_event_kinds_match_the_backend_enum() {
        let rust = include_str!("../../../../crates/aai-core/src/event.rs");
        let body = rust
            .split("pub enum EventKind {")
            .nth(1)
            .expect("EventKind enum")
            .split("\n}")
            .next()
            .unwrap();
        let backend: Vec<String> = body
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .map(|l| {
                let name = l.trim_end_matches(',');
                let mut snake = String::new();
                for (i, c) in name.chars().enumerate() {
                    if c.is_uppercase() && i > 0 {
                        snake.push('_');
                    }
                    snake.extend(c.to_lowercase());
                }
                snake
            })
            .collect();
        assert!(
            backend.len() > 30 && backend.contains(&"agent_model_switched".to_string()),
            "{backend:?}"
        );
        // The parse agrees with serde for a multi-word variant.
        assert_eq!(
            serde_json::to_value(aai_core::EventKind::AgentModelSwitched).unwrap(),
            "agent_model_switched"
        );

        let ts = include_str!("../../src/lib/api.ts");
        let list = ts
            .split("export const EVENT_KINDS = [")
            .nth(1)
            .expect("EVENT_KINDS")
            .split("] as const")
            .next()
            .unwrap();
        let frontend: Vec<String> = list
            .split(',')
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(
            frontend, backend,
            "apps/desktop/src/lib/api.ts EVENT_KINDS must mirror aai_core::EventKind"
        );
    }

    #[test]
    fn capability_grants_no_shell_fs_or_http_access() {
        let raw = include_str!("../capabilities/default.json");
        for forbidden in [
            "shell:",
            "fs:",
            "http:",
            "dialog:",
            "process:",
            "core:default",
            "core:webview:allow-create",
        ] {
            assert!(
                !raw.contains(forbidden),
                "capability must not grant {forbidden}"
            );
        }
    }
}
