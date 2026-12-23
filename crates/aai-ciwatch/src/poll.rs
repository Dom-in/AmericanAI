//! Polling one PR: head commit, workflow runs, check runs and commit
//! statuses, each with a conditional request, then the verdict. On Forgejo:
//! head commit, Actions runs and commit statuses.

use crate::api::{Fetched, GitHubApi, Host, enc, repo_path};
use crate::classify::{
    Verdict, evaluate, parse_external_checks, parse_pull, parse_runs, parse_statuses,
};
use crate::error::{CiError, CiResult};
use crate::failure::FailedCi;
use crate::forgejo;
use crate::model::{CheckInfo, CiState};
use crate::store::{EnabledRepo, PrRow};
use crate::watcher::{CiWatcher, PrOutcome, after};
use aai_git::RepoRef;
use chrono::{DateTime, Utc};
use serde_json::Value;

/// Read one list of results into `list`. `false` when GitHub says the token
/// has no right to it; nothing is then known, so nothing old is kept either.
async fn read_results(
    api: &dyn GitHubApi,
    path: &str,
    parse: fn(&Value) -> CiResult<Vec<CheckInfo>>,
    list: &mut Vec<CheckInfo>,
    etag: &mut Option<String>,
) -> CiResult<bool> {
    match api.get_json(path, etag.as_deref()).await {
        Ok(Fetched::Fresh { json, etag: new }) => {
            *list = parse(&json)?;
            *etag = new;
            Ok(true)
        }
        Ok(Fetched::NotModified) => Ok(true),
        Err(e) if e.lacks_right() => {
            list.clear();
            *etag = None;
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// GitHub: workflow runs, other apps' check runs and commit statuses, each
/// conditional on its ETag. Returns the verdict and whether all could be read.
async fn read_github(
    api: &dyn GitHubApi,
    base: &str,
    sha: &str,
    row: &mut PrRow,
) -> CiResult<(Verdict, bool)> {
    let runs_path = format!("{base}/actions/runs?head_sha={}&per_page=50", enc(sha));
    if let Fetched::Fresh { json, etag } =
        api.get_json(&runs_path, row.runs_etag.as_deref()).await?
    {
        row.runs = parse_runs(&json)?;
        row.runs_etag = etag;
    }
    let checks_path = format!(
        "{base}/commits/{}/check-runs?filter=latest&per_page=100",
        enc(sha)
    );
    // GitHub has no Checks right for fine-grained tokens, and an older
    // token may lack the one for commit statuses. GitHub Actions results
    // (above) are still watched then, but the state says that some
    // results could not be read.
    let checks_read = read_results(
        api,
        &checks_path,
        parse_external_checks,
        &mut row.checks,
        &mut row.checks_etag,
    )
    .await?;
    let statuses_path = format!("{base}/commits/{}/status?per_page=100", enc(sha));
    let statuses_read = read_results(
        api,
        &statuses_path,
        parse_statuses,
        &mut row.statuses,
        &mut row.statuses_etag,
    )
    .await?;
    let external = [row.checks.as_slice(), row.statuses.as_slice()].concat();
    Ok((
        evaluate(sha, &row.runs, &external),
        checks_read && statuses_read,
    ))
}

/// Forgejo: Actions runs and commit statuses (no check runs exist there).
/// Read whole each time: Forgejo's lists are small and paged, and an ETag
/// for one page cannot stand for the others. A token without the right to
/// a list leaves that list empty and the state partly read.
async fn read_forgejo(
    api: &dyn GitHubApi,
    base: &str,
    sha: &str,
    row: &mut PrRow,
) -> CiResult<(Verdict, bool)> {
    row.runs_etag = None;
    row.checks_etag = None;
    row.statuses_etag = None;
    row.checks.clear();
    let mut all_read = true;
    row.runs = match forgejo::read_runs(api, base, sha).await {
        Ok(runs) => runs,
        Err(e) if e.lacks_right() => {
            all_read = false;
            Vec::new()
        }
        Err(e) => return Err(e),
    };
    row.statuses = match forgejo::read_statuses(api, base, sha).await {
        Ok(statuses) => statuses,
        Err(e) if e.lacks_right() => {
            all_read = false;
            Vec::new()
        }
        Err(e) => return Err(e),
    };
    Ok((forgejo::evaluate(sha, &row.runs, &row.statuses), all_read))
}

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
                row.statuses_etag = None;
                row.runs.clear();
                row.checks.clear();
                row.statuses.clear();
                row.failing.clear();
            }
        }
        let sha = row
            .head_sha
            .clone()
            .ok_or_else(|| CiError::Decode("pull request without a head commit".into()))?;

        let (verdict, all_read) = match api.host() {
            Host::GitHub => read_github(api, &base, &sha, &mut row).await?,
            Host::Forgejo => read_forgejo(api, &base, &sha, &mut row).await?,
        };

        let cfg = &self.config;
        let (state, wait, outcome) = match verdict {
            Verdict::NoCi if !all_read => (CiState::PartlyRead, cfg.pending_interval, None),
            Verdict::NoCi => (CiState::None, cfg.pending_interval, None),
            Verdict::Pending => (CiState::Pending, cfg.pending_interval, None),
            Verdict::ActionRequired => (CiState::ActionRequired, cfg.pending_interval, None),
            Verdict::Cancelled => (CiState::Cancelled, cfg.retry_interval, None),
            Verdict::Infrastructure(reason) => {
                tracing::info!(pr = row.pr_number, %reason, "CI infrastructure failure; not the agent's");
                (CiState::Infrastructure, cfg.retry_interval, None)
            }
            Verdict::Passed => {
                self.on_passed(&row, &sha, all_read, now).await?;
                let state = if all_read {
                    CiState::Passed
                } else {
                    CiState::PartlyRead
                };
                (state, cfg.settled_interval, None)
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
    /// counter starts over, unless some results could not be read.
    async fn on_passed(
        &self,
        row: &PrRow,
        sha: &str,
        all_read: bool,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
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
                if all_read && (row.fix_attempts > 0 || row.owner_notified_at.is_some()) {
                    self.store
                        .reset_attempts(row.repository_id, row.pr_number)
                        .await?;
                }
            }
        }
        Ok(())
    }
}
