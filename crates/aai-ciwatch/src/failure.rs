//! A failed head commit: collect bounded evidence, tell infrastructure
//! failures apart, then claim once and create the fix task (or tell the owner).

use crate::api::{GitHubApi, repo_path};
use crate::classify::parse_jobs;
use crate::error::{CiError, CiResult};
use crate::logs::{failing_steps, infrastructure_reason};
use crate::model::{CheckInfo, CiState, FailedJobName, FailureSummary, JobEvidence, RunInfo};
use crate::store::{Claim, EnabledRepo, PrRow};
use crate::text::{FixTaskRequest, OwnerAlert};
use crate::watcher::{CiWatcher, PrOutcome};
use aai_git::RepoRef;
use chrono::{DateTime, Utc};

/// The failing part of a verdict.
pub(crate) struct FailedCi<'a> {
    pub sha: &'a str,
    pub runs: &'a [RunInfo],
    pub checks: &'a [CheckInfo],
}

/// Evidence gathered from the failed runs.
struct Evidence {
    summary: FailureSummary,
    jobs: Vec<JobEvidence>,
    omitted: usize,
    infra: Vec<String>,
}

/// The last `max` bytes of `s`, starting on a char boundary.
fn keep_end(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_string()
}

impl CiWatcher {
    pub(crate) async fn on_failed(
        &self,
        api: &dyn GitHubApi,
        repo: &RepoRef,
        er: &EnabledRepo,
        row: &PrRow,
        failed: FailedCi<'_>,
        now: DateTime<Utc>,
    ) -> CiResult<(CiState, Vec<String>, PrOutcome)> {
        let (repo_id, pr) = (row.repository_id, row.pr_number);
        // Dedup first: a handled commit costs no job or log requests.
        if let Some(f) = self.store.failure(repo_id, pr, failed.sha).await? {
            return Ok((
                CiState::Failed,
                f.summary.labels(),
                PrOutcome::State(CiState::Failed),
            ));
        }
        if self.gate.employee_paused(row.employee_id).await? {
            return Ok((
                CiState::Failed,
                Vec::new(),
                PrOutcome::Deferred("the employee who owns the PR is paused".into()),
            ));
        }
        let ev = self.collect(api, repo, &failed).await?;
        if ev.summary.jobs.is_empty() && ev.summary.checks.is_empty() && ev.omitted == 0 {
            let reason = ev
                .infra
                .first()
                .cloned()
                .unwrap_or_else(|| "the run failed without a failed job".into());
            tracing::info!(pr, %reason, "CI failure is not the agent's; will look again later");
            return Ok((
                CiState::Infrastructure,
                Vec::new(),
                PrOutcome::State(CiState::Infrastructure),
            ));
        }
        let labels = ev.summary.labels();
        let claim = self
            .store
            .claim_failure(repo_id, pr, er.max_fix_attempts, &ev.summary, now)
            .await?;
        let outcome = match claim {
            Claim::AlreadyHandled => PrOutcome::State(CiState::Failed),
            Claim::Suppressed => PrOutcome::Suppressed,
            Claim::Task { attempt } => {
                let request = FixTaskRequest {
                    repository_id: repo_id,
                    repo: repo.clone(),
                    pr_number: pr,
                    head_sha: failed.sha.to_string(),
                    employee_id: row.employee_id,
                    source_task_id: row.source_task_id,
                    attempt,
                    max_attempts: er.max_fix_attempts,
                    summary: ev.summary.clone(),
                    evidence: ev.jobs,
                    failed_checks: failed.checks.to_vec(),
                    omitted_jobs: ev.omitted,
                    host: api.host(),
                };
                match self.sink.create_fix_task(&request).await {
                    Ok(task) => {
                        self.store
                            .attach_task(repo_id, pr, failed.sha, task)
                            .await?;
                        PrOutcome::TaskCreated { task, attempt }
                    }
                    Err(e) => {
                        self.store
                            .release_claim(repo_id, pr, failed.sha, claim)
                            .await?;
                        return Err(e);
                    }
                }
            }
            Claim::NotifyOwner => {
                let last = self.store.latest_task(repo_id, pr).await?;
                let alert = OwnerAlert {
                    repository_id: repo_id,
                    repo: repo.clone(),
                    pr_number: pr,
                    head_sha: failed.sha.to_string(),
                    employee_id: row.employee_id,
                    attempts: er.max_fix_attempts,
                    last_task: last.and_then(|f| f.task_id),
                    failing: labels.clone(),
                };
                if let Err(e) = self.notifier.attempts_exhausted(&alert).await {
                    self.store
                        .release_claim(repo_id, pr, failed.sha, claim)
                        .await?;
                    return Err(e);
                }
                PrOutcome::OwnerNotified
            }
        };
        Ok((CiState::Failed, labels, outcome))
    }

    async fn collect(
        &self,
        api: &dyn GitHubApi,
        repo: &RepoRef,
        failed: &FailedCi<'_>,
    ) -> CiResult<Evidence> {
        let cfg = &self.config;
        let mut ev = Evidence {
            summary: FailureSummary {
                head_sha: failed.sha.to_string(),
                runs: failed.runs.iter().map(|r| (r.id, r.attempt)).collect(),
                jobs: Vec::new(),
                checks: failed.checks.iter().map(|c| c.name.clone()).collect(),
            },
            jobs: Vec::new(),
            omitted: 0,
            infra: Vec::new(),
        };
        let mut used = 0usize;
        let mut examined = 0usize;
        for run in failed.runs.iter().take(cfg.max_failed_runs) {
            let path = format!(
                "{}/actions/runs/{}/jobs?filter=latest&per_page=100",
                repo_path(repo),
                run.id
            );
            let json = match api.get_json(&path, None).await? {
                crate::api::Fetched::Fresh { json, .. } => json,
                crate::api::Fetched::NotModified => {
                    return Err(CiError::Decode("unexpected 304 for jobs".into()));
                }
            };
            for job in parse_jobs(&json)? {
                if !matches!(job.conclusion.as_deref(), Some("failure" | "timed_out")) {
                    continue; // cancelled siblings (fail-fast) are not failures
                }
                if examined >= cfg.max_failed_jobs {
                    ev.omitted += 1;
                    continue;
                }
                examined += 1;
                let log = match api.job_log_tail(repo, job.id, cfg.log_tail_per_job).await {
                    Ok(t) => Some(t),
                    // Expired or not visible: report without a log.
                    Err(CiError::NotFound(_) | CiError::Forbidden(_)) => None,
                    Err(e) => return Err(e),
                };
                if let Some(reason) =
                    infrastructure_reason(&job, log.as_ref().map(|l| l.text.as_str()))
                {
                    ev.infra.push(reason);
                    continue;
                }
                let steps = match &log {
                    Some(l) => failing_steps(
                        &l.text,
                        job.failed_steps.len(),
                        cfg.excerpt_per_step,
                        cfg.max_error_lines,
                    ),
                    None => Vec::new(),
                };
                let names = if job.failed_steps.is_empty() {
                    vec!["(unknown step)".to_string()]
                } else {
                    job.failed_steps.clone()
                };
                // Match the last failing blocks of the log to the failed step names.
                let offset = names.len().saturating_sub(steps.len());
                for (i, step) in names.iter().enumerate() {
                    ev.summary.jobs.push(FailedJobName {
                        run_id: run.id,
                        job: job.name.clone(),
                        step: step.clone(),
                    });
                    let found = i.checked_sub(offset).and_then(|k| steps.get(k));
                    // Error lines and excerpts share the task's total cap.
                    let mut error_lines = Vec::new();
                    for l in found.map(|s| s.errors.as_slice()).unwrap_or_default() {
                        if used + l.len() + 1 > cfg.total_excerpt_cap {
                            break;
                        }
                        used += l.len() + 1;
                        error_lines.push(l.clone());
                    }
                    let room = cfg.total_excerpt_cap.saturating_sub(used);
                    let excerpt = found
                        .map(|s| keep_end(&s.excerpt, room))
                        .unwrap_or_default();
                    used += excerpt.len();
                    ev.jobs.push(JobEvidence {
                        job: job.name.clone(),
                        step: step.clone(),
                        error_lines,
                        log_truncated: log.as_ref().is_some_and(|l| l.truncated)
                            || found.is_some_and(|s| s.excerpt.len() > excerpt.len()),
                        excerpt: if log.is_none() {
                            "(log not available)".into()
                        } else {
                            excerpt
                        },
                    });
                }
            }
        }
        ev.omitted += failed.runs.len().saturating_sub(cfg.max_failed_runs);
        Ok(ev)
    }
}
