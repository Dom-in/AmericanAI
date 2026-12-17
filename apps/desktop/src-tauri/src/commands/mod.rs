//! Tauri commands: thin wrappers over [`aai_app::AppCore`].
//!
//! Rules for this layer:
//! - no business logic: parse arguments, call one AppCore/Gateway method, map the error;
//! - every failure crosses as [`crate::error::ApiError`] (`{ code, message, .. }`);
//! - a command only exists for the webview once it is also named in
//!   `commands.list` (permission generation) and `capabilities/default.json`.

pub mod accounts;
pub mod activity;
pub mod chat;
pub mod models;
pub mod settings;
pub mod system;
pub mod usage;
