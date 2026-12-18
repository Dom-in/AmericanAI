//! "Remind me later": in memory for this app session only. Nothing about a
//! dismissed or cancelled popup is stored.

use crate::error::{KitResult, ProjectKitError};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The longest a tool can be hidden for.
pub const MAX_DISMISS_DAYS: i64 = 30;

#[derive(Default, Clone)]
pub struct DismissalBook {
    until: Arc<Mutex<HashMap<String, DateTime<Utc>>>>,
}

impl DismissalBook {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> KitResult<std::sync::MutexGuard<'_, HashMap<String, DateTime<Utc>>>> {
        self.until
            .lock()
            .map_err(|_| ProjectKitError::Invalid("the dismissal list lock was poisoned".into()))
    }

    /// Hide `prereq_id` until `until` (at most 30 days ahead; a past time un-hides it).
    pub fn dismiss(
        &self,
        prereq_id: &str,
        until: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        if prereq_id.trim().is_empty() || prereq_id.len() > 64 {
            return Err(ProjectKitError::Invalid("unknown prerequisite".into()));
        }
        if until > now + Duration::days(MAX_DISMISS_DAYS) {
            return Err(ProjectKitError::Invalid(format!(
                "a reminder can be put off for at most {MAX_DISMISS_DAYS} days"
            )));
        }
        let mut map = self.lock()?;
        if until <= now {
            map.remove(prereq_id);
        } else {
            map.insert(prereq_id.to_string(), until);
        }
        Ok(())
    }

    /// When `prereq_id` is hidden until, if that is still in the future.
    pub fn until(&self, prereq_id: &str, now: DateTime<Utc>) -> KitResult<Option<DateTime<Utc>>> {
        Ok(self.lock()?.get(prereq_id).copied().filter(|u| *u > now))
    }
}
