//! Tauri commands: thin wrappers over [`aai_app::AppCore`].
//!
//! Rules for this layer:
//! - no business logic: parse arguments, call one AppCore/Gateway method, map the error;
//! - every failure crosses as [`crate::error::ApiError`] (`{ code, message, .. }`);
//! - a command only exists for the webview once it is also named in
//!   `commands.list` (permission generation) and `capabilities/default.json`.

pub mod accounts;
pub mod activity;
pub mod agent_market;
pub mod apps;
pub mod assistant;
pub mod attachments;
pub mod audit;
pub mod automations;
pub mod backups;
pub mod chat;
pub mod chat_tools;
pub mod chatgpt;
pub mod companies;
pub mod context_meter;
pub mod draft_cards;
pub mod extensions;
pub mod file_library;
pub mod goals;
pub mod handbook;
pub mod learning;
pub mod lifecycle;
pub mod merged_done;
pub mod models;
pub mod notifications;
pub mod planning;
pub mod projects;
pub mod reports;
pub mod resources;
pub mod review_inbox;
pub mod reviews;
pub mod safe_mode;
pub mod search;
pub mod session;
pub mod settings;
pub mod system;
pub mod tasks;
pub mod team;
pub mod updates;
pub mod usage;
pub mod work;
// Integration modules (INTEGRATION_PLAN.md §3), appended by Batch A.
pub mod budget;
pub mod bundle;
pub mod checkup;
pub mod ci_watch;
pub mod digest;
pub mod ext_agents;
pub mod git;
pub mod grants;
pub mod helper_apps;
pub mod jobs;
pub mod mcp_sign_in;
pub mod model_catalog;
pub mod notify;
pub mod ownerlink;
pub mod pauses;
pub mod plan_first;
pub mod prereqs;
pub mod presence;
pub mod project_setup;
pub mod questions;
pub mod repo_sync;
pub mod rewind;
pub mod router;
pub mod run_status;
pub mod runs;
#[cfg(test)]
mod sign_in_check;
pub mod simple_start;
pub mod skill_market;
pub mod skill_proposals;
pub mod skill_tests;
pub mod skill_versions;
pub mod spend_check_in;
pub mod staffing;
pub mod steer;
pub mod suggested_work;
pub mod task_cost;
pub mod team_chat;
pub mod undo;
pub mod vendor_sign_in;
