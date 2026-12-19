//! The poller: [`RepoSync::tick`] is called by the application's timer. Each
//! call checks at most a few due repositories once and returns; there is no
//! loop here. Failures push the next check out exponentially, and repeated
//! authentication failures stop polling until a person saves the settings.

use crate::error::{SyncError, SyncResult, clip};
use crate::guard::{NoticeKind, OwnerNotice};
use crate::model::PollState;
use crate::outcome::{SyncRun, Trigger};
use crate::probe::ProbeError;
use crate::service::RepoSync;
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use serde::Serialize;

/// What one tick did.
#[derive(Debug, Default, Serialize)]
pub struct TickReport {
    /// The emergency stop is engaged: nothing was checked.
    pub emergency_stop: bool,
    /// Another tick was still running: nothing was checked.
    pub already_running: bool,
    pub checked: Vec<(RepositoryId, CheckResult)>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum CheckResult {
    /// The work branch has not moved since the last complete sync.
    Unchanged {
        base_sha: String,
    },
    Synced(Box<SyncRun>),
    /// Not kept up to date (or no longer selected).
    Skipped {
        reason: String,
    },
    /// The check failed; retried after back-off.
    Failed {
        error: String,
        next_check_at: DateTime<Utc>,
    },
    /// The credential was refused. `stopped` when polling stopped itself.
    AuthFailed {
        error: String,
        stopped: bool,
    },
    /// The repository is already being synced by another call.
    Busy,
}

impl RepoSync {
    /// Check every due repository (at most `max_repos_per_tick`). Cheap when
    /// nothing is due: one indexed query.
    pub async fn tick(&self, now: DateTime<Utc>) -> SyncResult<TickReport> {
        let mut report = TickReport::default();
        if self.guard.emergency_stopped() {
            report.emergency_stop = true;
            return Ok(report);
        }
        let Ok(_tick) = self.tick_lock.try_lock() else {
            report.already_running = true;
            return Ok(report);
        };
        for id in self.store.due(now, self.config.max_repos_per_tick).await? {
            if self.guard.emergency_stopped() {
                report.emergency_stop = true;
                break;
            }
            let result = match self.check_repo(id, now, Trigger::Schedule).await {
                Ok(r) => r,
                Err(SyncError::Busy(_)) => CheckResult::Busy,
                Err(e) => self.record_failure(id, now, &e.to_string()).await?,
            };
            report.checked.push((id, result));
        }
        Ok(report)
    }

    fn backoff(&self, interval: chrono::Duration, failures: u32) -> chrono::Duration {
        let factor = 1i32 << failures.min(6);
        (interval * factor)
            .min(self.config.max_backoff)
            .max(interval)
    }

    async fn record_failure(
        &self,
        id: RepositoryId,
        now: DateTime<Utc>,
        error: &str,
    ) -> SyncResult<CheckResult> {
        let settings = self.store.settings(id).await?;
        let mut state = self.store.state(id).await?;
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        state.last_checked_at = Some(now);
        state.last_error = Some(clip(error, 500));
        let next = now + self.backoff(settings.interval(), state.consecutive_failures);
        state.next_check_at = Some(next);
        self.store.put_state(id, &state).await?;
        tracing::warn!(repository = %id, error = %clip(error, 500), "repository sync check failed");
        Ok(CheckResult::Failed {
            error: clip(error, 500),
            next_check_at: next,
        })
    }

    async fn auth_failure(
        &self,
        repo: &aai_git::ConnectedRepo,
        mut state: PollState,
        now: DateTime<Utc>,
        error: &str,
    ) -> SyncResult<CheckResult> {
        let settings = self.store.settings(repo.id).await?;
        state.auth_failures = state.auth_failures.saturating_add(1);
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        state.last_checked_at = Some(now);
        state.last_error = Some(clip(error, 500));
        state.next_check_at =
            Some(now + self.backoff(settings.interval(), state.consecutive_failures));
        let stopped = state.auth_failures >= self.config.auth_failure_limit;
        if stopped {
            state.stopped_at = Some(now);
            state.stopped_reason = Some(format!(
                "authentication failed {} times in a row",
                state.auth_failures
            ));
        }
        self.store.put_state(repo.id, &state).await?;
        if stopped {
            self.guard
                .notify_owner(&OwnerNotice {
                    repository_id: repo.id,
                    repository: repo.full_name(),
                    kind: NoticeKind::PollingStopped,
                    message: format!(
                        "Keeping {} up to date stopped: the git credential was refused {} times in a row. Check the account's token, then save the repository's settings to resume. Last error: {}",
                        repo.full_name(),
                        state.auth_failures,
                        clip(error, 300)
                    ),
                })
                .await?;
        }
        Ok(CheckResult::AuthFailed {
            error: clip(error, 500),
            stopped,
        })
    }

    /// Fetch, compare with the last synced base, sync when it moved (or when
    /// the last sync left work deferred).
    pub(crate) async fn check_repo(
        &self,
        id: RepositoryId,
        now: DateTime<Utc>,
        trigger: Trigger,
    ) -> SyncResult<CheckResult> {
        let _lock = self.lock_repo(id)?;
        let repo = self.git.get_repository(id).await?;
        let settings = self.store.settings(id).await?;
        let mut state = self.store.state(id).await?;
        if trigger == Trigger::Schedule
            && !(settings.keep_up_to_date && settings.selected_for_agents)
        {
            return Ok(CheckResult::Skipped {
                reason: "not kept up to date".into(),
            });
        }
        if let Err(e) = self.probe.fetch(&repo, &Self::remotes(&settings)).await {
            return match e {
                ProbeError::Auth(m) => self.auth_failure(&repo, state, now, &m).await,
                ProbeError::Failed(m) => self.record_failure(id, now, &m).await,
            };
        }
        let base_sha = match self.base_head(&repo, &settings).await {
            Ok(sha) => sha,
            Err(e) => return self.record_failure(id, now, &e.to_string()).await,
        };
        state.last_checked_at = Some(now);
        state.last_seen_sha = Some(base_sha.clone());
        state.consecutive_failures = 0;
        state.auth_failures = 0;
        state.last_error = None;
        state.stopped_at = None;
        state.stopped_reason = None;
        state.next_check_at = Some(now + settings.interval());
        if trigger == Trigger::Schedule
            && state.last_synced_sha.as_deref() == Some(base_sha.as_str())
        {
            self.store.put_state(id, &state).await?;
            return Ok(CheckResult::Unchanged { base_sha });
        }
        let run = match self
            .run_sync(&repo, &settings, &base_sha, trigger, now)
            .await
        {
            Ok(run) => run,
            Err(e) => {
                self.store.put_state(id, &state).await?;
                return Err(e);
            }
        };
        if !run.outcomes.iter().any(|o| o.outcome.needs_retry()) {
            state.last_synced_sha = Some(base_sha);
            state.last_synced_at = Some(now);
        }
        self.store.put_state(id, &state).await?;
        Ok(CheckResult::Synced(Box::new(run)))
    }
}
