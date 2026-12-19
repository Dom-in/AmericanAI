//! Persisting [`NotifyPrefs`] in the existing `settings` key/value table.
//! No migration is needed (0050 stays unused).

use crate::error::{NotifyError, NotifyResult};
use crate::prefs::NotifyPrefs;
use aai_storage::Db;

/// Settings key under which the preferences are stored, as JSON.
pub const PREFS_KEY: &str = "notify.preferences";

/// The stored preferences, or the defaults when none were saved.
///
/// Stored preferences that no longer parse or validate are an error, not a
/// silent fallback to defaults: the owner chose them, and the app should
/// say so and offer a reset.
pub async fn load_prefs(db: &Db) -> NotifyResult<NotifyPrefs> {
    let prefs: Option<NotifyPrefs> = db.settings().get(PREFS_KEY).await?;
    let prefs = prefs.unwrap_or_default();
    prefs.validate().map_err(|e| match e {
        NotifyError::InvalidPrefs(m) => NotifyError::InvalidPrefs(format!("stored value: {m}")),
        other => other,
    })?;
    Ok(prefs)
}

/// Validate and save.
pub async fn save_prefs(db: &Db, prefs: &NotifyPrefs) -> NotifyResult<()> {
    prefs.validate()?;
    db.settings().set(PREFS_KEY, prefs).await?;
    Ok(())
}
