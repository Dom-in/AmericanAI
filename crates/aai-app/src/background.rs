//! Background ticks, started once by the host after startup recovery and the
//! automation engine (INTEGRATION_PLAN.md §2.24).
//!
//! One entry point, [`AppCore::spawn_background`], so the desktop `setup`
//! has a single line and the integration batches add their ticks here
//! instead of editing the host. Every tick uses `MissedTickBehavior::Skip`:
//! a slow pass is never followed by a burst of catch-up passes.
//!
//! Ticks that belong to services which are not connected yet (repository
//! sync, CI watch, owner link, notifications) are not started. Each has a
//! method here that the owning batch fills in.

use crate::AppCore;
use aai_core::CoreResult;
use chrono::{FixedOffset, Offset};
use std::time::Duration;

/// Intervals of the background ticks.
#[derive(Debug, Clone)]
pub struct BackgroundConfig {
    /// Runs waiting for a model are checked against account health.
    pub resource_watch: Duration,
    /// Retention and expiry: undo snapshots, staff proposals.
    pub housekeeping: Duration,
    /// How long undo snapshots are kept, and how much space they may take.
    pub undo_retention: aai_undo::Retention,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            resource_watch: Duration::from_secs(30),
            housekeeping: Duration::from_secs(60 * 60),
            undo_retention: aai_undo::Retention {
                max_age_days: Some(30),
                max_total_bytes: Some(1 << 30),
            },
        }
    }
}

/// The owner's UTC offset now, from the operating system's local time.
pub fn owner_utc_offset() -> FixedOffset {
    chrono::Local::now().offset().fix()
}

impl AppCore {
    /// Start every background tick. Call once, after
    /// `recover_interrupted_work` and `start_automation`.
    pub fn spawn_background(&self, config: BackgroundConfig) {
        self.spawn_resource_watch(config.resource_watch);
        self.spawn_housekeeping(config.housekeeping, config.undo_retention);
    }

    /// The hourly housekeeping tick. The first pass runs at once (startup).
    fn spawn_housekeeping(&self, every: Duration, retention: aai_undo::Retention) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if let Err(e) = core.housekeeping_pass(&retention).await {
                    tracing::warn!(error = %e, "background housekeeping did not finish");
                }
            }
        });
    }

    /// One housekeeping pass. Each step is independent: a failure is logged
    /// and the next step still runs.
    pub async fn housekeeping_pass(&self, retention: &aai_undo::Retention) -> CoreResult<()> {
        match self.undo.prune(retention.clone(), aai_core::now()).await {
            Ok(report) if !report.runs_removed.is_empty() => tracing::info!(
                runs = report.runs_removed.len(),
                blobs = report.blobs_removed,
                "removed old file snapshots"
            ),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not prune old file snapshots"),
        }
        match self.assistant.expire_staff_proposals().await {
            Ok(n) if n > 0 => tracing::info!(expired = n, "expired old staff proposals"),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not expire old staff proposals"),
        }
        Ok(())
    }
}
