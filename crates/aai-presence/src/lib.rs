//! Discord Rich Presence for AmericanAI.
//!
//! What a person's Discord friends see while AmericanAI runs: "Playing
//! AmericanAI · Running an AI company · 3 employees working", the AmericanAI
//! logo, the elapsed time and a "Try AmericanAI" button.
//!
//! The crate is split so the privacy rules can be tested without Discord:
//!
//! - [`PresenceSettings`]: the owner's choices (on/off, how much to share),
//!   stored in the existing `settings` table under [`SETTINGS_KEY`].
//! - [`PresenceState`]: the few facts the app hands over. It has no field for
//!   task text, prompts, file paths, conversation content or secrets, so the
//!   builder cannot leak them.
//! - [`build_activity`]: the pure `PresenceState` + settings -> [`Activity`]
//!   function.
//! - [`protocol`]: Discord's local IPC framing (op + length + JSON).
//! - [`Connector`]: how a connection to the Discord client is opened;
//!   [`IpcConnector`] is the real one, tests use an in-memory fake.
//! - [`spawn`]: the background service. Discord not running is a normal state;
//!   it retries with back-off (at most every 30 s), throttles updates to one
//!   per 15 s (latest wins), and clears the presence when turned off or shut
//!   down.

// A test-profile build changes where secrets go and what the app may find;
// it is for debug builds only and must never reach a release.
#[cfg(all(feature = "test-profile", not(debug_assertions)))]
compile_error!("test-profile is for debug builds only; a release must never contain it");

mod activity;
mod error;
pub mod protocol;
mod service;
mod settings;
mod state;
mod transport;

pub use activity::{
    Activity, ActivityAssets, ActivityButton, ActivityTimestamps, BUTTON_LABEL, BUTTON_URL,
    LARGE_IMAGE_KEY, LARGE_TEXT, MAX_TEXT_CHARS, SMALL_IDLE_KEY, SMALL_WORKING_KEY, build_activity,
    truncate_chars,
};
pub use error::{PresenceError, PresenceResult};
pub use service::{PresenceHandle, PresenceStatus, ServiceConfig, service, spawn};
pub use settings::{DetailLevel, PresenceSettings, SETTINGS_KEY, load_settings, save_settings};
pub use state::{Focus, PresenceState, sanitize_company_name, sanitize_repository_name};
pub use transport::{Connector, IpcConnector};

/// The AmericanAI application id in the Discord Developer Portal.
pub const DISCORD_APPLICATION_ID: &str = "1577250438200434739";
