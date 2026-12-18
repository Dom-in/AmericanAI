//! The owner's Discord sharing choices, stored in the existing `settings`
//! key/value table. No migration.

use crate::error::PresenceResult;
use aai_storage::Db;
use serde::{Deserialize, Serialize};

/// Settings key under which [`PresenceSettings`] are stored, as JSON.
pub const SETTINGS_KEY: &str = "presence.discord";

/// How much the presence says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailLevel {
    /// "Running an AI company" / "3 employees working". No names.
    #[default]
    Basic,
    /// Adds the company name and the current focus, e.g. "Fixing CI on
    /// AmericasM". Derived from the task category and the repository name,
    /// never from task text, prompts or file paths.
    Detailed,
}

/// What is shared on Discord. Discord shows it to the owner's friends and
/// servers, so every part can be turned off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresenceSettings {
    /// Show a presence at all. On by default, as the owner asked.
    pub enabled: bool,
    pub detail: DetailLevel,
    /// Show "elapsed 1:23:45" from when AmericanAI started.
    pub show_elapsed_time: bool,
    /// Show the "Try AmericanAI" button.
    pub show_button: bool,
}

impl Default for PresenceSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            detail: DetailLevel::Basic,
            show_elapsed_time: true,
            show_button: true,
        }
    }
}

/// The stored settings, or the defaults when none were saved. Missing fields
/// take their defaults; a stored value that does not parse is an error, not a
/// silent reset, so the app can say so.
pub async fn load_settings(db: &Db) -> PresenceResult<PresenceSettings> {
    Ok(db.settings().get(SETTINGS_KEY).await?.unwrap_or_default())
}

/// Save the settings.
pub async fn save_settings(db: &Db, settings: &PresenceSettings) -> PresenceResult<()> {
    db.settings().set(SETTINGS_KEY, settings).await?;
    Ok(())
}
