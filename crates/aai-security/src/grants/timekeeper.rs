//! The time grants are measured by.
//!
//! A grant that ends after some hours must not last longer because someone
//! set the computer's clock back. The latest time seen is remembered, in
//! memory together with time that cannot be set back ([`Clock::elapsed`]),
//! and in the database across restarts (migration `0135_timed_grants.sql`).
//! When the clock is clearly behind it, every "Allow for 24 hours" ends at
//! once. Standing grants keep the date the person was shown: a clock that
//! was wrong and got corrected should not cost them.
//!
//! What this cannot see: a clock set back while the application was closed,
//! when it still shows a later time than the application last saw.
//!
//! [`Clock::elapsed`]: crate::clock::Clock::elapsed

use super::{GrantPolicy, store};
use crate::actor::Actor;
use crate::audit::{AuditEntry, AuditOutcome};
use crate::error::SecurityResult;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Reason recorded on grants ended because the clock was set back.
pub const CLOCK_SET_BACK: &str = "the computer's clock was set back";

/// Computers correct their clock by moments all the time; that is not it.
const SLACK_SECS: i64 = 120;
/// Elapsed time and wall clock drift apart slowly: allow one second in this many.
const DRIFT: u32 = 5_000;
/// How far the stored time may lag behind.
const SAVE_EVERY_SECS: i64 = 30;

#[derive(Clone, Default)]
pub(super) struct TimeKeeper(Arc<Mutex<Option<Seen>>>);

struct Seen {
    /// The latest time, seen when `elapsed` had passed.
    at: DateTime<Utc>,
    elapsed: std::time::Duration,
    /// `elapsed` when this process first looked, for the drift allowance.
    since: std::time::Duration,
    saved: Option<DateTime<Utc>>,
}

fn signed(d: std::time::Duration) -> Duration {
    Duration::from_std(d).unwrap_or(Duration::MAX)
}

impl GrantPolicy {
    /// The time to measure grants by: never earlier than a time already seen,
    /// unless the clock was set back; then day grants are ended first.
    pub(super) async fn time(&self) -> SecurityResult<DateTime<Utc>> {
        let mut seen = self.time.0.lock().await;
        let wall = self.now();
        let elapsed = self.svc.inner.clock.elapsed();
        let (latest, since, saved) = match &*seen {
            Some(s) => (
                s.at.checked_add_signed(signed(elapsed.saturating_sub(s.elapsed)))
                    .unwrap_or(s.at),
                s.since,
                s.saved,
            ),
            None => {
                let stored = store::latest_time(self.pool()).await?;
                (stored.unwrap_or(wall), elapsed, stored)
            }
        };
        let slack = Duration::seconds(SLACK_SECS) + signed(elapsed.saturating_sub(since) / DRIFT);
        if latest - wall > slack {
            // Forget the old time only after the grants have ended: if ending
            // them fails, the next question finds the clock set back again.
            self.end_day_grants(latest, wall).await?;
            store::save_time(self.pool(), wall).await?;
            *seen = Some(Seen {
                at: wall,
                elapsed,
                since: elapsed,
                saved: Some(wall),
            });
            return Ok(wall);
        }
        let now = wall.max(latest);
        let stale = saved.is_none_or(|s| now - s >= Duration::seconds(SAVE_EVERY_SECS));
        if stale {
            store::save_time(self.pool(), now).await?;
        }
        *seen = Some(Seen {
            at: now,
            elapsed,
            since,
            saved: if stale { Some(now) } else { saved },
        });
        Ok(now)
    }

    /// Remember the time, and end day grants if the clock was set back. Called
    /// every minute, so little can go unnoticed across a restart.
    pub async fn keep_time(&self) -> SecurityResult<()> {
        self.time().await.map(drop)
    }

    async fn end_day_grants(
        &self,
        latest: DateTime<Utc>,
        wall: DateTime<Utc>,
    ) -> SecurityResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let mut ended = Vec::new();
        for id in store::open_day_ids(&mut *tx).await? {
            if store::revoke(&mut *tx, id, "system", CLOCK_SET_BACK, wall).await? {
                ended.push(id);
            }
        }
        tx.commit().await?;
        tracing::warn!(ended = ended.len(), %latest, now = %wall, "the clock was set back; grants for 24 hours have ended");
        for id in ended {
            let grant = self.get(id).await?;
            self.svc
                .inner
                .audit
                .record(
                    AuditEntry::custom(
                        &Actor::System,
                        "grant.revoke",
                        "grant",
                        AuditOutcome::Allowed,
                    )
                    .with_resource_id(id.to_string())
                    .with_company(grant.company)
                    .with_reason(CLOCK_SET_BACK)
                    .with_details(json!({
                        "employee": grant.employee,
                        "tool": grant.tool,
                        "latest_time_seen": latest,
                        "clock_shows": wall,
                    })),
                )
                .await?;
        }
        Ok(())
    }
}
