//! When each person last looked at Home, for the "while you were away" recap.
//!
//! One marker per signed-in person, kept in the settings store under a key
//! that names the person. The marker is only a time: what happened since is
//! read with the person's own scoped reads (briefing, finished tasks, open
//! questions, usage), so nobody sees another company's work through it.

use crate::AppCore;
use aai_core::CoreResult;
use aai_security::UserId;
use chrono::{DateTime, Utc};

const KEY_PREFIX: &str = "home.last_looked.";

fn key(user: UserId) -> String {
    format!("{KEY_PREFIX}{user}")
}

impl AppCore {
    /// When `user` last looked at Home, if ever.
    pub async fn last_looked(&self, user: UserId) -> CoreResult<Option<DateTime<Utc>>> {
        Ok(self.db.settings().get(&key(user)).await?)
    }

    /// Record that `user` looks at Home at `at` and return when they looked
    /// before. The marker never moves backwards, so a clock step or a late
    /// call cannot make old work look new again.
    pub async fn mark_looked(
        &self,
        user: UserId,
        at: DateTime<Utc>,
    ) -> CoreResult<Option<DateTime<Utc>>> {
        let previous = self.last_looked(user).await?;
        if previous.is_none_or(|p| at > p) {
            self.db.settings().set(&key(user), &at).await?;
        }
        Ok(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[tokio::test]
    async fn first_look_has_no_previous_then_returns_the_last_one() {
        let core = AppCore::open_in_memory().await.unwrap();
        let user = UserId::new();
        let t0 = Utc::now();
        assert_eq!(core.mark_looked(user, t0).await.unwrap(), None);
        let t1 = t0 + Duration::hours(3);
        assert_eq!(core.mark_looked(user, t1).await.unwrap(), Some(t0));
        assert_eq!(core.last_looked(user).await.unwrap(), Some(t1));
    }

    #[tokio::test]
    async fn each_person_has_their_own_marker() {
        let core = AppCore::open_in_memory().await.unwrap();
        let (a, b) = (UserId::new(), UserId::new());
        let t0 = Utc::now();
        core.mark_looked(a, t0).await.unwrap();
        assert_eq!(core.last_looked(b).await.unwrap(), None);
        assert_eq!(core.mark_looked(b, t0).await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_marker_never_moves_backwards() {
        let core = AppCore::open_in_memory().await.unwrap();
        let user = UserId::new();
        let t0 = Utc::now();
        core.mark_looked(user, t0).await.unwrap();
        let earlier = t0 - Duration::hours(1);
        assert_eq!(core.mark_looked(user, earlier).await.unwrap(), Some(t0));
        assert_eq!(core.last_looked(user).await.unwrap(), Some(t0));
    }
}
