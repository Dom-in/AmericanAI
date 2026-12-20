//! Polling one PR: head commit, workflow runs and check runs, each with a
//! conditional request, then the verdict.

use crate::api::{Fetched, GitHubApi, enc, repo_path};
use crate::classify::{Verdict, evaluate, parse_external_checks, parse_pull, parse_runs};
use crate::error::{CiError, CiResult};
use crate::failure::FailedCi;
use crate::model::CiState;
use crate::store::{EnabledRepo, PrRow};
use crate::watcher::{CiWatcher, PrOutcome, after};
use aai_git::RepoRef;
use chrono::{DateTime, Utc};

impl CiWatcher {
    pub(crate) async fn poll_pr(
        &self,
        api: &dyn GitHubApi,
        repo: &RepoRef,
        er: &EnabledRepo,
        mut row: PrRow,
        now: DateTime<Utc>,
    ) -> CiResult<PrOutcome> {
        let base = repo_path(repo);
        let pr_path = format!("{base}/pulls/{}", row.pr_number);
        // Without a known head an ETag cannot stand in for the response.
        let pr_etag = row.head_sha.as_ref().and(row.pr_etag.as_deref());
        if let Fetched::Fresh { json, etag } = api.get_json(&pr_path, pr_etag).await? {
            let (open, sha) = parse_pull(&json)?;
            row.pr_etag = etag;
            if !open {
                row.closed_at = Some(now);
                row.next_check_at = None;
                self.finish(row, now).await?;
                return Ok(PrOutcome::Closed);
            }
            if row.head_sha.as_deref() != Some(sha.as_str()) {
                // A new push: everything known about the old head is stale.
                row.head_sha = Some(sha);
                row.runs_etag = None;
                row.checks_etag = None;
                row.runs.clear();
                row.checks.clear();
                row.failing.clear();
            }
        }
        let sha = row
            .head_sha
            .clone()
            .ok_or_else(|| CiError::Decode("pull request without a head commit".into()))?;

        let runs_path = format!("{base}/actions/runs?head_sha={}&per_page=50", enc(&sha));
        if let Fetched::Fresh { json, etag } =
            api.get_json(&runs_path, row.runs_etag.as_deref()).await?
        {
            row.runs = parse_runs(&json)?;
            row.runs_etag = etag;
        }
        let checks_path = format!(
            "{base}/commits/{}/check-runs?filter=latest&per_page=100",
            enc(&sha)
        );
        match api.get_json(&checks_path, row.checks_etag.as_deref()).await {
            Ok(Fetched::Fresh { json, etag }) => {
                row.checks = parse_external_checks(&json)?;
                row.checks_etag = etag;
            }
            Ok(Fetched::NotModified) => {}
            // GitHub has no Checks right for fine-grained tokens. Results of
            // other CI services cannot be read with one; GitHub Actions can
            // (above), so the watch goes on with those. The account screen
            // says so when the token is connected.
            Err(CiError::Forbidden(reason)) => {
                tracing::debug!(pr = row.pr_number, %reason, "check runs are not readable with this token; watching GitHub Actions only");
                row.checks.clear();
                row.checks_etag = None;
            }
            Err(e) => return Err(e),
        }

        let cfg = &self.config;
        let (state, wait, outcome) = match evaluate(&sha, &row.runs, &row.checks) {
            Verdict::NoCi => (CiState::None, cfg.pending_interval, None),
            Verdict::Pending => (CiState::Pending, cfg.pending_interval, None),
            Verdict::ActionRequired => (CiState::ActionRequired, cfg.pending_interval, None),
            Verdict::Cancelled => (CiState::Cancelled, cfg.retry_interval, None),
            Verdict::Infrastructure(reason) => {
                tracing::info!(pr = row.pr_number, %reason, "CI infrastructure failure; not the agent's");
                (CiState::Infrastructure, cfg.retry_interval, None)
            }
            Verdict::Passed => {
                self.on_passed(&row, &sha, now).await?;
                (CiState::Passed, cfg.settled_interval, None)
            }
            Verdict::Failed { runs, checks } => {
                let (state, failing, outcome) = self
                    .on_failed(
                        api,
                        repo,
                        er,
                        &row,
                        FailedCi {
                            sha: &sha,
                            runs: &runs,
                            checks: &checks,
                        },
                        now,
                    )
                    .await?;
                row.failing = failing;
                let wait = match state {
                    CiState::Failed if !matches!(outcome, PrOutcome::Deferred(_)) => {
                        cfg.settled_interval
                    }
                    CiState::Failed => cfg.pending_interval,
                    _ => cfg.retry_interval,
                };
                (state, wait, Some(outcome))
            }
        };
        if state != CiState::Failed {
            row.failing.clear();
        }
        row.state = state;
        row.next_check_at = Some(after(now, wait));
        self.finish(row, now).await?;
        Ok(outcome.unwrap_or(PrOutcome::State(state)))
    }

    async fn finish(&self, mut row: PrRow, now: DateTime<Utc>) -> CiResult<()> {
        row.consecutive_errors = 0;
        row.last_error = None;
        row.last_checked_at = Some(now);
        self.store.save_poll(&row, now).await
    }

    /// Green. If this very commit failed before, a re-run passed: the failed
    /// steps are possibly flaky. Otherwise a fix worked and the attempt
    /// counter starts over.
    async fn on_passed(&self, row: &PrRow, sha: &str, now: DateTime<Utc>) -> CiResult<()> {
        match self
            .store
            .failure(row.repository_id, row.pr_number, sha)
            .await?
        {
            Some(f) if !f.flaky => {
                let rerun_passed = f.summary.runs.iter().any(|(id, attempt)| {
                    row.runs.iter().any(|r| r.id == *id && r.attempt > *attempt)
                });
                if rerun_passed && !f.summary.jobs.is_empty() {
                    tracing::info!(
                        pr = row.pr_number,
                        "failed CI passed on re-run: possibly flaky"
                    );
                    self.store
                        .mark_flaky(row.repository_id, row.pr_number, &f.summary, now)
                        .await?;
                }
            }
            Some(_) => {}
            None => {
                if row.fix_attempts > 0 || row.owner_notified_at.is_some() {
                    self.store
                        .reset_attempts(row.repository_id, row.pr_number)
                        .await?;
                }
            }
        }
        Ok(())
    }
}
