//! AmericanAI desktop shell.
//!
//! Composition only: open [`aai_app::AppCore`] in the app data directory, start
//! logging, forward bus events to the webview and register the command set.
//! Behaviour lives in the `aai-*` crates.

mod commands;
mod desk_notify;
mod desk_phone;
mod error;
mod events;
mod external_links;
mod gate;
mod lifecycle;
mod logging;
mod recovery;
mod save_dialog;
mod startup;
mod state;
#[cfg(any(feature = "test-profile", test))]
mod test_profile;
mod updater;

use aai_app::AppCore;
use aai_app::recovery::starts::{StartMode, Starts};
use state::AppState;
use tauri::Manager;

/// Overrides the data directory (development and automated checks).
const DATA_DIR_ENV: &str = "AMERICANAI_DATA_DIR";

/// A JSON file of scripted mock answers (debug builds only; see `aai_app::mock_script_from_json`).
const MOCK_SCRIPT_ENV: &str = "AMERICANAI_MOCK_SCRIPT";
/// How often runs waiting for a model are checked against account health.
const RESOURCE_WATCH: std::time::Duration = std::time::Duration::from_secs(30);

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "test-profile")]
    let chosen = Some(test_profile::current().data.clone());
    #[cfg(not(feature = "test-profile"))]
    let chosen = std::env::var_os(DATA_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from);
    let data_dir = match chosen {
        Some(dir) => dir,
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

    // Counted before anything that can fail; repeated failures open the
    // recovery window and nothing else.
    let starts = recovery::begin(&data_dir);
    if starts.mode() == StartMode::Recovery {
        let state = recovery::RecoveryState::new(data_dir, log_dir);
        return recovery::open(app, starts, state, log_guard);
    }
    recovery::open_main_window(app)?;

    let core = match tauri::async_runtime::block_on(AppCore::open(&data_dir)) {
        Ok(core) => core,
        Err(e) => {
            tracing::error!(error = %e, data_dir = %data_dir.display(), "could not open the application database");
            starts.note_failure(&e.to_string());
            // Flush the log line before the process ends.
            drop(log_guard);
            startup::fail(
                "The application database could not be opened.",
                &e.to_string(),
                &data_dir,
            );
        }
    };
    // After a restore, before anything can write an audit entry.
    let restore_checked =
        tauri::async_runtime::block_on(state::StartupAudit::after_restore(&starts, &core));
    tauri::async_runtime::block_on(recovery::apply_layout_reset(&starts, &core));
    if core.is_stopped() {
        tracing::warn!(
            "emergency stop is engaged from a previous session; model activity stays halted until it is released"
        );
    }
    events::forward(app.handle().clone(), &core.bus);
    events::forward_notifications(app.handle().clone(), &core.notifications);
    events::forward_assistant(app.handle().clone(), &core.assistant);
    events::forward_team_chat(app.handle().clone(), &core);
    events::forward_voice(app.handle().clone(), &core.voice);
    events::forward_communication(app.handle().clone(), &core);

    tauri::async_runtime::block_on(async {
        if cfg!(debug_assertions)
            && let Some(path) = std::env::var_os(MOCK_SCRIPT_ENV).filter(|v| !v.is_empty())
        {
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
        if starts.is_safe() {
            tracing::warn!(
                "safe start: unfinished runs, automations, background checks and the phone link stay off"
            );
            return;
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
    });
    // Automations start after interrupted work is reconciled, so a run they
    // trigger never races startup recovery.
    let automation = match (!starts.is_safe())
        .then(|| tauri::async_runtime::block_on(core.start_automation()))
    {
        None => None,
        Some(Ok(handle)) => {
            let r = handle.recovery();
            tracing::info!(
                requeued = r.requeued.len(),
                needs_verification = r.needs_verification.len(),
                failed = r.failed.len(),
                "automation engine started"
            );
            Some(handle)
        }
        Some(Err(e)) => {
            tracing::error!(error = %e, "the automation engine could not start; automations will not run this session");
            None
        }
    };
    // Only when the owner left it on; it opens no port otherwise.
    if !starts.is_safe() {
        tauri::async_runtime::block_on(core.start_bridge());
    }
    // Every background tick (resource watch, housekeeping, ...): see aai_app::background.
    if !starts.is_safe() {
        tauri::async_runtime::block_on(async {
            core.spawn_background(aai_app::background::BackgroundConfig {
                resource_watch: RESOURCE_WATCH,
                ..Default::default()
            })
        });
    }
    let owner = tauri::async_runtime::block_on(state::OwnerSession::start(&core));
    // The result is kept for the webview: a failed or incomplete trail is shown
    // as a banner. The check reads every entry, so the window does not wait for
    // it, except after a restore (above).
    let startup_audit = restore_checked.unwrap_or_else(|| state::StartupAudit::spawn(core.clone()));

    owner.attach(app.handle().clone());
    let presence = commands::presence::start(&core, owner.is_locked());
    // Desktop toasts (v0.1.1).
    desk_notify::start(app, &core);
    // The owner's phone link (v0.1.1).
    desk_phone::start(app, &core, !starts.is_safe());
    app.manage(log_guard);
    app.manage(AppState {
        core,
        data_dir,
        log_dir,
        owner,
        automation: tokio::sync::Mutex::new(automation),
        bundle_plans: tokio::sync::Mutex::default(),
        analysis_picks: tokio::sync::Mutex::default(),
        presence,
        startup_audit,
    });
    commands::presence::spawn_presence_feed(app.handle().clone());
    commands::updates::spawn_startup_check(app.handle().clone());
    // Closing the window, the tray and keeping the computer awake (v0.1.2).
    lifecycle::start(app.handle());
    tracing::info!("backend initialised");
    starts.note_shown();
    app.manage(starts);
    Ok(())
}

pub fn run() {
    // Started by the app itself to run the speech models: no window, no data.
    if aai_app::voice::run_if_asked() {
        return;
    }
    let context = tauri::generate_context!();
    // Before any window or database is opened: with a copy of the app already
    // running (perhaps behind its tray icon), show that one and end.
    #[cfg(feature = "test-profile")]
    let data = test_profile::start(&context.config().identifier);
    #[cfg(not(feature = "test-profile"))]
    let data = std::env::var(DATA_DIR_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| context.config().identifier.clone());
    let name = lifecycle::instance::event_name(&data);
    let Some(instance) =
        lifecycle::instance::InstanceGuard::acquire(&name, lifecycle::instance::PATIENCE)
    else {
        eprintln!("AmericanAI is already running; its window was brought to the front.");
        return;
    };
    let handler: Box<dyn Fn(tauri::ipc::Invoke) -> bool + Send + Sync> =
        Box::new(tauri::generate_handler![
            commands::accounts::provider_catalog,
            commands::accounts::accounts_list,
            commands::accounts::account_add,
            commands::accounts::account_update,
            commands::accounts::account_remove,
            commands::accounts::account_reset_health,
            commands::chatgpt::chatgpt_accounts,
            commands::chatgpt::chatgpt_sign_in,
            commands::chatgpt::chatgpt_sign_in_cancel,
            commands::chatgpt::chatgpt_sign_out,
            commands::chatgpt::chatgpt_set_background_use,
            commands::chatgpt::chatgpt_welcome_seen,
            commands::chatgpt::chatgpt_open_usage,
            commands::accounts::connection_test_plan,
            commands::accounts::test_connection,
            commands::models::models_discover,
            commands::models::models_list,
            commands::models::model_add_manual,
            commands::models::model_set_overrides,
            commands::models::local_probe,
            commands::models::local_probe_all,
            commands::models::local_detect,
            commands::models::model_probe_run,
            commands::models::model_probe_results,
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
            commands::resources::resources_overview,
            commands::resources::fallback_order_set,
            commands::resources::routing_preview,
            commands::search::global_search,
            commands::settings::settings_get,
            commands::settings::settings_set,
            commands::away::home_mark_looked,
            commands::settings::company_safety_settings_get,
            commands::system::emergency_stop_get,
            commands::system::emergency_stop_set,
            commands::system::system_info,
            commands::lifecycle::lifecycle_status,
            commands::lifecycle::lifecycle_prefs_set,
            commands::lifecycle::lifecycle_close,
            commands::lifecycle::lifecycle_texts_set,
            commands::safe_mode::startup_ready,
            commands::safe_mode::safe_mode_active,
            commands::safe_mode::safe_mode_leave,
            recovery::commands::recovery_overview,
            recovery::commands::recovery_backups,
            recovery::commands::recovery_log,
            recovery::commands::recovery_open_folder,
            recovery::commands::recovery_start,
            recovery::commands::recovery_reset_layout,
            recovery::commands::recovery_restore_plan,
            recovery::commands::recovery_restore_stage,
            recovery::commands::recovery_unfinished_restore,
            recovery::commands::recovery_undo_unfinished_restore,
            commands::companies::company_templates,
            commands::companies::company_template,
            commands::companies::companies_list,
            commands::companies::company_create,
            commands::companies::company_create_from_template,
            commands::companies::company_update,
            commands::companies::company_delete_preview,
            commands::companies::company_delete_stop,
            commands::companies::company_delete,
            commands::companies::deleted_companies_list,
            commands::companies::company_overview,
            commands::companies::org_view,
            commands::companies::department_create,
            commands::companies::employee_profile,
            commands::companies::employee_hire,
            commands::companies::employee_update,
            commands::companies::employee_set_status,
            commands::companies::employee_reinstate,
            commands::companies::employee_comeback,
            commands::companies::employee_bring_back,
            commands::companies::employee_retire,
            commands::companies::employee_change_manager,
            commands::companies::employee_move_department,
            commands::tasks::tasks_list,
            commands::tasks::task_board,
            commands::tasks::task_get,
            commands::tasks::task_create,
            commands::tasks::task_kind_suggest,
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
            commands::work::work_overlaps,
            commands::work::work_review_waits,
            commands::work::work_start_held,
            commands::work::work_counts,
            commands::work::work_resume_waiting,
            commands::work::work_dismiss_error,
            commands::work::agent_runs,
            commands::work::run_get,
            commands::work::run_wall,
            commands::run_status::run_status,
            commands::run_status::employee_run_status,
            commands::run_status::run_keep_going,
            commands::run_status::task_hold,
            commands::work::briefing,
            commands::reviews::approvals_pending,
            commands::reviews::approvals_decided,
            commands::reviews::approval_approve,
            commands::reviews::approval_reject,
            commands::draft_cards::draft_card,
            commands::draft_cards::draft_card_approve,
            commands::draft_cards::draft_edits,
            commands::reviews::reviews_pending,
            commands::reviews::review_complete,
            commands::reviews::review_send_back,
            commands::review_inbox::review_inbox,
            commands::review_inbox::review_inbox_mark_seen,
            commands::review_inbox::review_inbox_approve,
            commands::review_inbox::review_inbox_complete,
            commands::goals::company_goals,
            commands::goals::company_goal_save,
            commands::goals::company_goal_link,
            commands::handbook::company_handbook,
            commands::handbook::company_handbook_save,
            commands::knowledge::knowledge_overview,
            commands::knowledge::knowledge_document,
            commands::knowledge::knowledge_search,
            commands::knowledge::knowledge_save,
            commands::knowledge::knowledge_delete,
            commands::knowledge::knowledge_open_file,
            commands::outcomes::outcome_jobs,
            commands::outcomes::outcome_job_create,
            commands::outcomes::outcome_job_start,
            commands::outcomes::outcome_job_pause,
            commands::outcomes::outcome_job_resume,
            commands::outcomes::outcome_job_stop,
            commands::outcomes::outcome_job_limits,
            commands::simple_start::simple_start_models,
            commands::simple_start::simple_start_begin,
            commands::simple_start::simple_start_connect,
            commands::merged_done::task_merge_status,
            commands::merged_done::task_merge_check,
            commands::merged_done::merge_waits,
            commands::merged_done::project_merge_rule,
            commands::merged_done::project_merge_rule_set,
            commands::attachments::attachment_add,
            commands::attachments::attachment_remove,
            commands::attachments::attachment_open,
            commands::attachments::conversation_attachments,
            commands::attachments::attachments_check,
            commands::learning::employee_lessons,
            commands::learning::employee_review_stats,
            commands::learning::lesson_delete,
            commands::learning::learning_set_enabled,
            commands::learning::company_learning,
            commands::learning::task_learned,
            commands::learning::learned_decide,
            commands::learning::employee_memory,
            commands::learning::employee_memory_update,
            commands::learning::employee_memory_delete,
            commands::learning::employee_memory_forget_all,
            commands::automations::automation_templates,
            commands::automations::automations_list,
            commands::automations::automation_create,
            commands::automations::automation_create_hook,
            commands::automations::schedule_phrase_read,
            commands::automations::scheduled_task_preview,
            commands::automations::automation_create_scheduled_task,
            commands::automations::automation_set_enabled,
            commands::automations::automation_delete,
            commands::automations::automation_run_now,
            commands::automations::automation_runs,
            commands::automations::automation_run_get,
            commands::automations::automation_approvals,
            commands::automations::automation_decide,
            commands::automations::automation_cancel_run,
            commands::automations::automation_resolve,
            commands::apps::apps_list,
            commands::apps::app_connect,
            commands::apps::app_test,
            commands::apps::app_accept_tools,
            commands::apps::app_disconnect,
            commands::apps::github_account_use,
            commands::apps::github_tools_use_account,
            commands::extensions::mcp_servers,
            commands::extensions::mcp_server_add,
            commands::extensions::mcp_approve_launch,
            commands::extensions::mcp_refresh_tools,
            commands::mcp_sign_in::mcp_sign_in_plan,
            commands::mcp_sign_in::mcp_sign_in,
            commands::mcp_sign_in::mcp_sign_in_cancel,
            commands::mcp_sign_in::mcp_sign_out,
            commands::extensions::mcp_set_tool,
            commands::extensions::mcp_update_server,
            commands::extensions::mcp_server_remove,
            commands::extensions::mcp_approve_for_employees,
            commands::extensions::mcp_revoke_for_employees,
            commands::extensions::skill_packages,
            commands::extensions::skill_package_set_enabled,
            commands::extensions::extension_grants,
            commands::extensions::extension_grant_set,
            commands::extensions::mcp_set_tool_approval,
            commands::extensions::skill_review,
            commands::skill_versions::skill_versions,
            commands::skill_versions::skill_version_restore,
            commands::skill_tests::skill_tests,
            commands::skill_tests::skill_testers,
            commands::skill_tests::skill_test_save,
            commands::skill_tests::skill_test_delete,
            commands::skill_tests::skill_test_start,
            commands::skill_tests::skill_test_judge,
            commands::extensions::skill_stage,
            commands::extensions::skill_approve,
            commands::extensions::skill_reject,
            commands::extensions::skill_uninstall,
            commands::extensions::skill_assign,
            commands::extensions::skill_unassign,
            commands::skill_market::skill_marketplace,
            commands::skill_market::skill_suggested_sources,
            commands::skill_market::skill_source_add,
            commands::skill_market::skill_source_remove,
            commands::skill_market::skill_source_set_enabled,
            commands::skill_market::skill_source_refresh,
            commands::skill_market::skill_market_add,
            commands::skill_market::skill_market_remove_builtin,
            commands::skill_market::skill_essentials_add,
            commands::skill_market::skill_add_to,
            commands::skill_market::skill_remove_from,
            commands::skill_market::skill_placements,
            commands::skill_market::skill_official_remove,
            commands::team::company_work_state,
            commands::team::company_work_start,
            commands::team::company_work_stop,
            commands::team::tasks_completed_since,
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
            commands::autopilot::autopilot_start,
            commands::autopilot::autopilot_session,
            commands::autopilot::autopilot_list,
            commands::autopilot::autopilot_stop,
            commands::assistant::assistant_conversation,
            commands::assistant::assistant_delegations,
            commands::assistant::assistant_proposals,
            commands::assistant::assistant_send,
            commands::assistant::assistant_set_pause,
            commands::assistant::assistant_confirm_proposal,
            commands::assistant::assistant_dismiss_proposal,
            commands::assistant::assistant_today,
            commands::audit::audit_list,
            commands::audit::audit_integrity,
            commands::audit::audit_verify,
            commands::backups::backup_status,
            commands::backups::backups_list,
            commands::backups::backup_history,
            commands::backups::backup_create,
            commands::backups::backup_cancel,
            commands::backups::backup_export,
            commands::backups::restore_plan,
            commands::backups::restore_stage,
            commands::backups::restore_cancel_staged,
            commands::backups::restore_discard_previous,
            commands::backups::restore_restart,
            commands::reports::report_build,
            commands::session::session_state,
            commands::session::session_unlock,
            commands::session::session_recover,
            commands::session::session_lock,
            commands::session::session_reauthenticate,
            commands::session::lock_enable,
            commands::session::lock_disable,
            commands::notifications::notifications_list,
            commands::notifications::notifications_unread_count,
            commands::notifications::notification_mark_read,
            commands::notifications::notifications_mark_all_read,
            commands::updates::update_status,
            commands::updates::update_check,
            commands::updates::update_download,
            commands::updates::update_install,
            // Integration (INTEGRATION_PLAN.md §3), in commands.list order.
            commands::model_catalog::catalog_search,
            commands::model_catalog::catalog_get,
            commands::model_catalog::catalog_listing_status,
            commands::model_catalog::catalog_refresh,
            commands::model_catalog::catalog_add_manual,
            commands::model_catalog::catalog_edit,
            commands::model_catalog::catalog_reset_capability,
            commands::model_catalog::catalog_remove_manual,
            commands::model_catalog::catalog_set_settings,
            commands::model_catalog::catalog_set_price,
            commands::model_catalog::catalog_set_tier,
            commands::ext_agents::ext_agents_list,
            commands::ext_agents::ext_agent_save,
            commands::ext_agents::ext_agent_set_enabled,
            commands::ext_agents::ext_agent_remove,
            commands::ext_agents::ext_agent_status,
            commands::ext_agents::ext_agent_open_login,
            commands::ext_agents::ext_agent_approvals,
            commands::ext_agents::ext_agent_decide,
            commands::ext_agents::ext_agent_refusals,
            commands::ext_agents::ext_agent_ask_again,
            commands::ext_agents::ext_agent_repos,
            commands::ext_agents::ext_agent_set_repo_trusted,
            commands::ext_agents::ext_agent_staffing,
            commands::ext_agents::ext_agent_set_staffing,
            commands::ext_agents::boss_app_choices,
            commands::ext_agents::boss_app_of,
            commands::ext_agents::boss_app_set,
            commands::ext_agents::ext_agent_limit_plan,
            commands::ext_agents::ext_agent_set_limit_plan,
            commands::ext_agents::ext_agent_allow_files,
            commands::vendor_sign_in::vendor_sign_ins,
            commands::vendor_sign_in::vendor_sign_in,
            commands::vendor_sign_in::vendor_sign_in_start,
            commands::vendor_sign_in::vendor_sign_in_cancel,
            commands::vendor_sign_in::vendor_sign_out,
            commands::vendor_sign_in::vendor_accounts,
            commands::vendor_sign_in::vendor_account_add,
            commands::vendor_sign_in::vendor_account_remove,
            commands::vendor_sign_in::vendor_set_default,
            commands::vendor_sign_in::vendor_open_page,
            commands::staffing::staffing_get_chain,
            commands::staffing::staffing_save_chain,
            commands::staffing::staffing_propose_chain,
            commands::staffing::staffing_check_chain,
            commands::staffing::staffing_model_options,
            commands::staffing::staffing_chain_history,
            commands::staffing::staffing_revert_chain,
            commands::staffing::staffing_eligibility,
            commands::staffing::staffing_list_tiers,
            commands::staffing::staffing_set_tier,
            commands::staffing::staffing_tier_history,
            commands::staffing::staffing_suggest_tiers,
            commands::staffing::staffing_get_requirements,
            commands::staffing::staffing_set_requirements,
            commands::staffing::staffing_get_family_hints,
            commands::staffing::staffing_set_family_hints,
            commands::staffing::staffing_get_suggest_rules,
            commands::staffing::staffing_set_suggest_rules,
            commands::staffing::staffing_grant_override,
            commands::staffing::staffing_revoke_override,
            commands::staffing::staffing_list_overrides,
            commands::staffing::staffing_connected_pool,
            commands::staffing::staffing_check_draft_chain,
            commands::staffing::staffing_propose_draft_chain,
            commands::staffing::staffing_get_boss_setup,
            commands::staffing::staffing_set_boss_setup,
            commands::staffing::staffing_list_boss_proposals,
            commands::staffing::staffing_decide_boss_proposal,
            commands::staffing::staffing_reset_boss_retries,
            commands::staffing::company_create_with_boss,
            commands::router::router_fallback_status,
            commands::router::router_breakers,
            commands::router::router_default_chain_get,
            commands::router::router_default_chain_set,
            commands::jobs::job_profiles_list,
            commands::jobs::job_profile_get,
            commands::jobs::job_profile_check,
            commands::jobs::job_profile_create,
            commands::jobs::job_profile_clone,
            commands::jobs::job_profile_update,
            commands::jobs::job_profile_delete,
            commands::jobs::job_known_tools,
            commands::jobs::job_draft,
            commands::jobs::job_check_tools,
            commands::jobs::job_hire_models,
            commands::jobs::job_hire_preview,
            commands::jobs::job_hire_confirm,
            commands::jobs::job_rules_unclear,
            commands::jobs::job_hire_proposals_list,
            commands::jobs::job_hire_proposal_decide,
            commands::agent_market::agent_marketplace,
            commands::agent_market::agent_add_to_company,
            commands::agent_market::agent_remove_from_company,
            commands::agent_market::company_hiring_options,
            commands::agent_market::agent_model_fit,
            commands::agent_market::employee_template_preview,
            commands::agent_market::employee_template_save,
            commands::analysis::analysis_go_ahead,
            commands::analysis::analysis_files_pick,
            commands::analysis::analysis_files_allow,
            commands::analysis::analysis_files_withdraw,
            commands::git::git_accounts_list,
            commands::git::github_connect,
            commands::git::github_access,
            commands::git::github_saved_access,
            commands::git::github_repositories,
            commands::git::github_disconnect,
            commands::git::github_open_page,
            commands::git::forgejo_connect,
            commands::git::forgejo_open_tokens,
            commands::git::git_connect_repository,
            commands::git::repo_finish_choices,
            commands::git::repo_finish_choice_set,
            commands::git::task_pull_requests,
            commands::git::repo_pull_requests,
            commands::git::pull_request_open,
            commands::git::pull_request_guide,
            commands::git::git_repository_assign,
            commands::git::git_repository_download,
            commands::git::git_repository_forget,
            commands::git::git_repository_pick_folder,
            commands::work_place::task_work_place,
            commands::work_place::task_work_place_choose,
            commands::work_place::task_folder_open,
            commands::repo_sync::repo_sync_list,
            commands::repo_sync::repo_sync_remote_branches,
            commands::repo_sync::repo_sync_work_branch_preview,
            commands::repo_sync::repo_sync_settings_set,
            commands::repo_sync::repo_sync_confirm_retarget,
            commands::repo_sync::repo_sync_agent_branches,
            commands::repo_sync::repo_sync_stale_branches,
            commands::repo_sync::repo_sync_preview,
            commands::repo_sync::repo_sync_now,
            commands::repo_sync::repo_sync_history,
            commands::repo_sync::repo_sync_assign_branch,
            commands::repo_sync::repo_sync_release_branch,
            commands::repo_sync::repo_sync_request_cleanup,
            commands::repo_sync::repo_sync_execute_cleanup,
            commands::repo_sync::repo_sync_approvals,
            commands::repo_sync::repo_sync_approval_decide,
            commands::ci_watch::ci_watch_status,
            commands::ci_watch::ci_watch_pr_status,
            commands::ci_watch::ci_watch_settings_get,
            commands::ci_watch::ci_watch_settings_set,
            commands::ci_watch::pr_comments_status,
            commands::ci_watch::pr_comments_settings_get,
            commands::ci_watch::pr_comments_settings_set,
            commands::project_setup::project_setup_get,
            commands::project_setup::project_setup_detect,
            commands::project_setup::project_plan_save,
            commands::project_setup::project_plan_reset,
            commands::project_setup::project_build_settings_set,
            commands::project_setup::project_prereqs_check,
            commands::project_setup::project_preview_rules,
            commands::repo_actions::repo_actions,
            commands::repo_actions::repo_action_check,
            commands::repo_actions::repo_action_approve,
            commands::repo_actions::repo_action_remove,
            commands::repo_actions::repo_action_folder_changes,
            commands::repo_actions::repo_action_start_point_refresh,
            commands::repo_actions::repo_action_run,
            commands::repo_actions::repo_action_run_get,
            commands::repo_actions::repo_action_run_stop,
            commands::repo_actions::repo_action_use_as_proof,
            commands::dev_workspaces::dev_workspaces,
            commands::dev_workspaces::dev_workspace,
            commands::dev_workspaces::dev_workspace_diff,
            commands::dev_workspaces::dev_workspace_open_folder,
            commands::dev_workspaces::dev_workspace_cleanup_preview,
            commands::dev_workspaces::dev_workspace_clean_up,
            commands::prereqs::prereqs_list_missing,
            commands::prereqs::prereqs_request_install,
            commands::prereqs::prereqs_install_status,
            commands::prereqs::prereqs_cancel_install,
            commands::prereqs::prereqs_dismiss,
            commands::prereqs::prereqs_list_assignees,
            commands::prereqs::prereqs_open_download_page,
            commands::voice::voice_status,
            commands::voice::voice_settings_get,
            commands::voice::voice_settings_set,
            commands::voice::voice_install,
            commands::voice::voice_install_cancel,
            commands::voice::voice_remove,
            commands::voice::voice_open_page,
            commands::voice::voice_listen_start,
            commands::voice::voice_listen_finish,
            commands::voice::voice_listen_cancel,
            commands::voice::voice_open_microphone_settings,
            commands::voice::voice_voices,
            commands::voice::voice_speak_start,
            commands::voice::voice_speak_add,
            commands::voice::voice_speak_end,
            commands::voice::voice_speak_stop,
            commands::voice::voice_message_finish,
            commands::voice::voice_message_attach,
            commands::voice::voice_messages,
            commands::voice::voice_message_play,
            commands::voice::voice_hands_free_start,
            commands::voice::voice_hands_free_next,
            commands::voice::voice_message_remove,
            commands::helper_apps::helper_apps_list,
            commands::helper_apps::helper_apps_check,
            commands::helper_apps::helper_app_job,
            commands::helper_apps::helper_app_start,
            commands::helper_apps::helper_app_cancel,
            commands::helper_apps::helper_app_open_page,
            commands::bridge::bridge_status,
            commands::bridge::bridge_accept_computers,
            commands::bridge::bridge_set_on,
            commands::bridge::bridge_new_code,
            commands::bridge::bridge_cancel_code,
            commands::bridge::bridge_join,
            commands::bridge::bridge_confirm,
            commands::bridge::bridge_set_permission,
            commands::bridge::bridge_set_main_address,
            commands::bridge::bridge_remove,
            commands::bridge::bridge_start_over,
            commands::bridge::bridge_work_models,
            commands::bridge::bridge_work_pick_folder,
            commands::bridge::bridge_work_allow,
            commands::bridge::bridge_work_without_asking,
            commands::bridge::bridge_work_answer,
            commands::bridge::bridge_work_stop,
            commands::bridge::bridge_hand_over,
            commands::bridge::bridge_take_back,
            commands::bridge::bridge_hand_over_of,
            commands::budget::budget_caps,
            commands::budget::budget_status,
            commands::budget::budget_spend_warnings,
            commands::budget::budget_dismiss_spend_warning,
            commands::budget::budget_set_cap,
            commands::budget::budget_remove_cap,
            commands::budget::budget_set_allow_unpriced,
            commands::budget::budget_incidents,
            commands::budget::budget_resolve_incident,
            commands::spend_check_in::spend_check_in_amount,
            commands::spend_check_in::spend_check_in_set,
            commands::spend_check_in::spend_check_ins,
            commands::spend_check_in::spend_check_in_answer,
            commands::task_cost::task_cost_preview,
            commands::task_cost::task_spend_meter,
            commands::test_runs::test_runs_list,
            commands::test_runs::test_run_get,
            commands::test_runs::test_runs_code,
            commands::test_runs::test_run_repositories,
            commands::test_runs::test_run_use_as_proof,
            commands::save_as::save_as_conversation,
            commands::save_as::save_as_task,
            commands::unasked::unasked_view,
            commands::unasked::unasked_set,
            commands::unasked::unasked_save,
            commands::grants::grants_list,
            commands::grants::grant_allow_for_run,
            commands::grants::grant_allow_for_day,
            commands::grants::grant_create_standing,
            commands::grants::grant_revoke,
            commands::grants::grant_set_forbid_standing,
            commands::grants::grants_hard_refused,
            commands::grants::guard_overview,
            commands::grants::guard_set_patterns,
            commands::grants::grant_options,
            commands::plan_first::plan_first_get,
            commands::plan_first::plan_first_set,
            commands::plan_first::task_plan_first,
            commands::plan_first::task_plan_edit,
            commands::thinking::thinking_get,
            commands::thinking::thinking_set,
            commands::pauses::org_pause,
            commands::pauses::org_resume,
            commands::pauses::org_active_pauses,
            commands::pauses::work_held,
            commands::pauses::org_paused_employees,
            commands::pauses::org_pause_history,
            commands::pauses::employee_wake_rules,
            commands::pauses::employee_wake_rules_set,
            commands::pauses::company_quiet_thresholds,
            commands::pauses::company_quiet_thresholds_set,
            commands::pauses::company_quiet_runs,
            commands::automations::automation_health_summary,
            commands::automations::automation_health,
            commands::automations::automation_incidents,
            commands::automations::automation_acknowledge_incident,
            commands::automations::automation_company_model_cap,
            commands::automations::automation_company_model_cap_set,
            commands::automations::schedule_calendar,
            commands::automations::automation_cost_limit_set,
            commands::automations::github_watches_list,
            commands::automations::github_watch_create,
            commands::automations::automation_run_options_set,
            commands::automations::automation_ask_set,
            commands::automations::automation_check_choices,
            commands::automations::automation_check_set,
            commands::automations::automation_model_set,
            commands::update_posts::update_posts_list,
            commands::update_posts::update_post_create,
            commands::update_posts::update_post_update,
            commands::update_posts::update_post_set_enabled,
            commands::update_posts::update_post_remove,
            commands::update_posts::update_post_test,
            commands::update_posts::update_post_repository_private,
            commands::skill_proposals::skill_proposals_list,
            commands::skill_proposals::skill_proposal_get,
            commands::skill_proposals::skill_proposal_edit,
            commands::skill_proposals::skill_proposal_approve,
            commands::skill_proposals::skill_proposal_reject,
            commands::skill_proposals::skill_save_run,
            commands::skill_proposals::skill_schedule_create,
            commands::skill_proposals::skill_curator_plan,
            commands::skill_proposals::skill_curator_apply,
            commands::skill_proposals::skill_upkeep,
            commands::skill_proposals::skill_requirements,
            commands::assistant::assistant_delegation_history,
            commands::assistant::assistant_clarifications,
            commands::assistant::assistant_choose_company,
            commands::assistant::assistant_dismiss_clarification,
            commands::assistant::assistant_review_company,
            commands::assistant::assistant_staff_proposals,
            commands::assistant::assistant_accept_staff_proposal,
            commands::assistant::assistant_reject_staff_proposal,
            commands::suggested_work::suggested_work,
            commands::suggested_work::suggested_work_set,
            commands::checkup::checkup_run,
            commands::checkup::checkup_apply_fix,
            commands::checkup::storage_report,
            commands::checkup::storage_set_retention,
            commands::checkup::storage_apply_retention,
            commands::checkup::storage_compact,
            commands::undo::undo_recent_runs,
            commands::undo::undo_changes,
            commands::undo::undo_restore_run,
            commands::undo::undo_restore_file,
            commands::undo::undo_set_kept,
            commands::file_library::file_library_list,
            commands::file_library::file_library_preview,
            commands::rewind::run_rewind_preview,
            commands::rewind::run_rewind,
            commands::rewind::run_rewinds,
            commands::context_meter::context_meter,
            commands::context_meter::context_compact,
            commands::questions::questions_open,
            commands::questions::question_answer,
            commands::steer::note_send,
            commands::steer::run_notes,
            commands::steer::task_notes,
            commands::team_chat::team_chat_list,
            commands::team_chat::team_chat_page,
            commands::team_chat::team_chat_post,
            commands::team_chat::team_chat_mark_read,
            commands::team_chat::team_chat_send_held,
            commands::team_chat::team_chat_allow,
            commands::team_chat::team_chat_edit,
            commands::team_chat::team_chat_remove,
            commands::team_chat::team_chat_stop,
            commands::team_chat::team_chat_run,
            commands::team_chat::team_chat_wakes,
            commands::team_chat::team_chat_set_wakes,
            commands::chat_tools::team_chat_pins,
            commands::chat_tools::team_chat_set_pinned,
            commands::chat_tools::team_chat_set_archived,
            commands::chat_tools::team_chat_mark_unread,
            commands::chat_tools::team_chat_reply,
            commands::chat_tools::chat_lessons,
            commands::chat_tools::chat_lesson_add,
            commands::communication::communication_list,
            commands::communication::communication_page,
            commands::communication::communication_search,
            commands::communication::communication_mark_read,
            commands::communication::channel_post,
            commands::communication::channel_announce,
            commands::communication::channel_create,
            commands::communication::channel_update,
            commands::communication::channel_set_archived,
            commands::bundle::bundle_export,
            commands::bundle::bundle_export_file,
            commands::bundle::bundle_preview,
            commands::bundle::bundle_set_value,
            commands::bundle::bundle_exclude,
            commands::bundle::bundle_rename,
            commands::bundle::bundle_apply,
            commands::bundle::bundle_accept_permission,
            commands::presence::presence_settings_get,
            commands::presence::presence_settings_set,
            commands::presence::presence_status,
            commands::presence::presence_preview,
            commands::digest::digest_needs_attention,
            commands::digest::digest_badges,
            commands::digest::digest_today,
            commands::runs::run_report,
            commands::notify::notify_prefs_get,
            commands::notify::notify_prefs_set,
            commands::notify::notify_focus,
            commands::notify::notify_digest_status,
            commands::notify::notify_digest_now,
            commands::notify::notify_test,
            commands::ownerlink::ownerlink_status,
            commands::ownerlink::ownerlink_setup,
            commands::ownerlink::ownerlink_pair,
            commands::ownerlink::ownerlink_cancel_pairing,
            commands::ownerlink::ownerlink_unpair,
            commands::ownerlink::ownerlink_pause,
            commands::ownerlink::ownerlink_resume,
            commands::ownerlink::ownerlink_test,
            commands::ownerlink::ownerlink_disable,
            commands::ownerlink::ownerlink_events,
            commands::discord_bot::discord_bot_status,
            commands::discord_bot::discord_bot_setup,
            commands::discord_bot::discord_bot_add_person,
            commands::discord_bot::discord_bot_remove_person,
            commands::discord_bot::discord_bot_pair,
            commands::discord_bot::discord_bot_cancel_pairing,
            commands::discord_bot::discord_bot_add_channel,
            commands::discord_bot::discord_bot_set_details,
            commands::discord_bot::discord_bot_remove_channel,
            commands::discord_bot::discord_bot_set_approver,
            commands::discord_bot::discord_bot_pause,
            commands::discord_bot::discord_bot_resume,
            commands::discord_bot::discord_bot_disable,
            commands::discord_bot::discord_bot_events,
        ]);
    let result = tauri::Builder::default()
        // Signed self-update; off until tauri.conf.json carries a key and endpoint (updater.rs).
        .plugin(tauri_plugin_updater::Builder::new().build())
        // OS toasts, raised from Rust only (desk_notify.rs).
        .plugin(tauri_plugin_notification::init())
        // The system save dialog, opened from Rust only (save_dialog.rs); the webview has no dialog permission.
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(focused) => {
                desk_notify::window_focused(window.app_handle(), *focused);
            }
            tauri::WindowEvent::CloseRequested { api, .. } => {
                lifecycle::close_requested(window, api);
            }
            tauri::WindowEvent::Resized(_) => lifecycle::window_resized(window),
            _ => {}
        })
        .manage(updater::UpdaterState::default())
        .setup(move |app| {
            setup(app)?;
            let handle = app.handle().clone();
            instance.watch(move || {
                if !recovery::show_window(&handle) {
                    lifecycle::show_window(&handle);
                }
            });
            app.manage(instance);
            Ok(())
        })
        .invoke_handler(move |invoke| {
            // The lock gate runs before any handler (see gate.rs). It also
            // refuses once the session has expired (OwnerSession::admits).
            let command = invoke.message.command();
            if !gate::allowed_while_locked(command)
                && let Some(state) = invoke.message.webview().try_state::<AppState>()
                && !state.owner.admits(command)
            {
                invoke.resolver.reject(state::locked_error());
                return true;
            }
            handler(invoke)
        })
        .build(context);
    let app = match result {
        Ok(app) => app,
        Err(e) => {
            tracing::error!(error = %e, "AmericanAI stopped with an error");
            eprintln!("AmericanAI could not start: {e}");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        if !matches!(event, tauri::RunEvent::Exit) {
            return;
        }
        // From here a second start waits for this one to end and takes over.
        if let Some(instance) = handle.try_state::<lifecycle::instance::InstanceGuard>() {
            instance.closing();
        }
        lifecycle::before_exit(handle);
        if let Some(starts) = handle.try_state::<Starts>() {
            starts.note_exit();
        }
        // Absent while the recovery window is open.
        if let Some(state) = handle.try_state::<AppState>() {
            tauri::async_runtime::block_on(async {
                state.stop_automation().await;
                // MCP server programs started this session end with the app.
                state.core.shutdown_mcp().await;
                // Clears what Discord shows and closes the pipe (at most 3 s).
                state.presence.shutdown().await;
                desk_phone::shutdown(handle).await;
            });
        }
        // Last: a restart may start the next process now.
        if let Some(instance) = handle.try_state::<lifecycle::instance::InstanceGuard>() {
            instance.release();
        }
    });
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

    #[test]
    fn frontend_assistant_commands_match_the_command_list() {
        // The assistant screen lists every command it calls; each must be
        // granted. (Other screens may call further `assistant_*` commands.)
        let listed: std::collections::BTreeSet<&str> = include_str!("../commands.list")
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("assistant_"))
            .collect();
        let ts = include_str!("../../src/lib/api-assistant.ts");
        let frontend: std::collections::BTreeSet<&str> = ts
            .split("export const ASSISTANT_COMMANDS = [")
            .nth(1)
            .expect("ASSISTANT_COMMANDS")
            .split("] as const")
            .next()
            .unwrap()
            .split(',')
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
            .collect();
        assert!(frontend.len() >= 8, "{frontend:?}");
        let missing: Vec<_> = frontend.difference(&listed).collect();
        assert!(missing.is_empty(), "not in commands.list: {missing:?}");
        // The webview event the screen listens to is the one forwarded.
        assert!(ts.contains(&format!("\"{}\"", crate::events::ASSISTANT_MESSAGE)));
    }

    #[test]
    fn assistant_wire_shapes_match_the_frontend() {
        use aai_assistant::{DelegationOutcome, LinkKind, MessageKind, TurnAction};
        let ts = include_str!("../../src/lib/api-assistant.ts");
        let word = |v: serde_json::Value| v.as_str().unwrap().to_string();
        for v in [
            DelegationOutcome::Completed,
            DelegationOutcome::Failed,
            DelegationOutcome::Cancelled,
            DelegationOutcome::Rejected,
            DelegationOutcome::Applied,
            DelegationOutcome::Removed,
        ] {
            let w = word(serde_json::to_value(v).unwrap());
            assert!(
                ts.contains(&format!("\"{w}\"")),
                "DelegationOutcome {w} missing in api-assistant.ts"
            );
        }
        for v in [
            MessageKind::Owner,
            MessageKind::Confirmation,
            MessageKind::Report,
            MessageKind::Answer,
            MessageKind::Clarify,
            MessageKind::Proposal,
            MessageKind::Refusal,
            MessageKind::Notice,
        ] {
            let w = word(serde_json::to_value(v).unwrap());
            assert!(ts.contains(&format!("\"{w}\"")), "MessageKind {w} missing");
        }
        for v in [
            LinkKind::Task,
            LinkKind::Project,
            LinkKind::PlanSession,
            LinkKind::Company,
            LinkKind::Proposal,
            LinkKind::File,
            LinkKind::Commit,
            LinkKind::PullRequest,
            LinkKind::Url,
            LinkKind::Run,
        ] {
            let w = word(serde_json::to_value(v).unwrap());
            assert!(ts.contains(&format!("\"{w}\"")), "LinkKind {w} missing");
        }
        let tagged = serde_json::to_value(TurnAction::Clarified).unwrap();
        assert_eq!(tagged, serde_json::json!({ "type": "clarified" }));
        assert!(ts.contains("{ type: \"clarified\" }"));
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
