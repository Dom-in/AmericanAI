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
    /// Employees whose wake timer is on are checked this often (the timer's
    /// own interval is at least five minutes).
    pub wake_timer: Duration,
    /// Employees of companies that switched it on are asked for a next task
    /// after finishing one (see [`crate::suggested_work`]).
    pub suggested_work: Duration,
    /// Check-ins and deadlines of "own this result" jobs.
    pub outcome_checks: Duration,
    /// Permissions for 24 hours: note the time, and end them if the clock was
    /// set back.
    pub grant_clock: Duration,
    /// Retention and expiry: undo snapshots, staff proposals, what deleted
    /// companies left outside the database.
    pub housekeeping: Duration,
    /// How long undo snapshots are kept, and how much space they may take.
    pub undo_retention: aai_undo::Retention,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            resource_watch: Duration::from_secs(30),
            wake_timer: Duration::from_secs(60),
            suggested_work: Duration::from_secs(2 * 60),
            outcome_checks: Duration::from_secs(60),
            grant_clock: Duration::from_secs(60),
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
        self.spawn_wake_timer(config.wake_timer);
        self.spawn_suggested_work(config.suggested_work);
        self.spawn_outcome_checks(config.outcome_checks);
        self.spawn_grant_clock(config.grant_clock);
        self.spawn_housekeeping(config.housekeeping, config.undo_retention);
        // Repository sync and CI watch (see `repos`).
        self.spawn_repo_ticks(crate::repos::REPO_TICK_INTERVAL);
        // Updates to Discord channels (see `update_posts`).
        self.spawn_update_posts(crate::repos::REPO_TICK_INTERVAL);
    }

    /// Keep the time permissions for 24 hours end by, so that a clock set back
    /// is noticed also when no employee works.
    fn spawn_grant_clock(&self, every: Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if let Err(e) = core.grants.keep_time().await {
                    tracing::warn!(error = %e, "could not note the time for permissions that end");
                }
            }
        });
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

    /// The wake timer tick (CR-15): see [`crate::safety::wakes`].
    fn spawn_wake_timer(&self, every: Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                match core.wake_pass(aai_core::now()).await {
                    Ok(r) if !r.started.is_empty() => {
                        tracing::info!(count = r.started.len(), "wake timer started work")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "wake timer pass failed"),
                }
            }
        });
    }

    /// One housekeeping pass. Each step is independent: a failure is logged
    /// and the next step still runs.
    pub async fn housekeeping_pass(&self, retention: &aai_undo::Retention) -> CoreResult<()> {
        match self.undo.prune(*retention, aai_core::now()).await {
            Ok(report) if !report.runs_removed.is_empty() => tracing::info!(
                runs = report.runs_removed.len(),
                blobs = report.blobs_removed,
                "removed old file snapshots"
            ),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not prune old file snapshots"),
        }
        if let Err(e) = self.finish_company_deletions().await {
            tracing::warn!(error = %e, "could not finish removing what a deleted company left");
        }
        match self.assistant.expire_staff_proposals().await {
            Ok(n) if n > 0 => tracing::info!(expired = n, "expired old staff proposals"),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "could not expire old staff proposals"),
        }
        match self.vault.sweep().await {
            Ok(n) if n > 0 => tracing::info!(
                removed = n,
                "removed the hidden part of held calls that cannot run any more"
            ),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "could not remove the hidden part of old held calls")
            }
        }
        Ok(())
    }
}
