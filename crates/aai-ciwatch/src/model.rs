//! Types shared by the watcher, the store and the status API.

use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// CI state of a PR's head commit, as shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    /// Not polled yet.
    Unknown,
    /// No workflow run or check exists for the head commit.
    None,
    Pending,
    Passed,
    Failed,
    /// Cancelled (by hand or by CI concurrency). Not the agent's fault.
    Cancelled,
    /// Runner lost, job never started, timed out without test output.
    Infrastructure,
    /// A maintainer must approve the workflow run.
    ActionRequired,
    /// Nothing that could be read failed or is running, but GitHub does not
    /// let this token read all results. Never to be taken for `Passed`.
    PartlyRead,
}

impl CiState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::None => "none",
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Infrastructure => "infrastructure",
            Self::ActionRequired => "action_required",
            Self::PartlyRead => "partly_read",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "unknown" => Self::Unknown,
            "none" => Self::None,
            "pending" => Self::Pending,
            "passed" => Self::Passed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "infrastructure" => Self::Infrastructure,
            "action_required" => Self::ActionRequired,
            "partly_read" => Self::PartlyRead,
            _ => return None,
        })
    }
}

/// A workflow run for the head commit (latest attempt), compact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInfo {
    pub id: u64,
    pub name: String,
    pub head_sha: String,
    pub event: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub attempt: u32,
}

/// A result from outside GitHub Actions: another app's check run, or a commit
/// status (Actions jobs are covered through their workflow runs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckInfo {
    pub name: String,
    pub app: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub title: Option<String>,
}

/// A job of a failed run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobInfo {
    pub id: u64,
    pub run_id: u64,
    pub name: String,
    pub conclusion: Option<String>,
    pub runner_name: Option<String>,
    /// Names of steps that concluded `failure`, in step order.
    pub failed_steps: Vec<String>,
    /// Whether the job reported any step at all.
    pub has_steps: bool,
}

/// What failed on one head commit. Stored with the dedup row; holds names
/// and ids only, never log text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureSummary {
    pub head_sha: String,
    /// (run id, attempt) of each failed run.
    pub runs: Vec<(u64, u32)>,
    pub jobs: Vec<FailedJobName>,
    /// Failing checks from other apps.
    pub checks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedJobName {
    pub run_id: u64,
    pub job: String,
    pub step: String,
}

impl FailureSummary {
    /// Names for the UI: `job › step` and external checks.
    pub fn labels(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .jobs
            .iter()
            .map(|j| format!("{} › {}", j.job, j.step))
            .collect();
        out.extend(self.checks.iter().cloned());
        out
    }
}

/// Evidence for one failed job, in memory only (goes into the fenced task text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEvidence {
    pub job: String,
    pub step: String,
    /// Error lines found in the log (bounded).
    pub error_lines: Vec<String>,
    /// The end of the failing step's log (bounded).
    pub excerpt: String,
    pub log_truncated: bool,
}

/// A job/step that failed and then passed on a re-run of the same commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakyRecord {
    pub head_sha: String,
    pub run_id: u64,
    pub job: String,
    pub step: String,
    pub detected_at: DateTime<Utc>,
}

/// Per-PR CI status for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCiStatus {
    pub repository_id: RepositoryId,
    pub pr_number: u64,
    pub employee_id: EmployeeId,
    pub head_sha: Option<String>,
    pub state: CiState,
    /// Failing jobs (`job › step`) and checks; names come from the workflow
    /// files of the PR, so render them as plain text.
    pub failing: Vec<String>,
    /// Fix task for the current head, if one was created.
    pub fix_task: Option<TaskId>,
    pub attempts: u32,
    pub max_attempts: u32,
    /// The attempt cap was reached and the owner was told.
    pub owner_notified_at: Option<DateTime<Utc>>,
    pub possibly_flaky: Vec<FlakyRecord>,
    pub closed: bool,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

/// Per-repository settings the owner controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchSettings {
    pub enabled: bool,
    pub max_fix_attempts: u32,
}

impl Default for WatchSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_fix_attempts: 3,
        }
    }
}

/// Polling cadence and evidence bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    /// While runs are in progress (a full run of a big project takes long).
    pub pending_interval: Duration,
    /// After a settled state (passed, failed and handled, no CI).
    pub settled_interval: Duration,
    /// After cancelled or infrastructure failures: look again later.
    pub retry_interval: Duration,
    /// Error back-off: doubles per consecutive error up to this.
    pub max_backoff: Duration,
    /// PRs polled per tick across all repositories.
    pub max_prs_per_tick: usize,
    pub max_failed_runs: usize,
    pub max_failed_jobs: usize,
    /// Bytes of each failed job's log fetched (from the end).
    pub log_tail_per_job: usize,
    /// Bytes of excerpt kept per failed step.
    pub excerpt_per_step: usize,
    /// Bytes of excerpts in one task, all jobs together.
    pub total_excerpt_cap: usize,
    pub max_error_lines: usize,
    /// Review comments: quiet time after the newest one before they are filed,
    /// so the single comments of one review become one task.
    pub comment_settle: Duration,
    /// Review comments: file them after this long even if more keep coming.
    pub comment_max_wait: Duration,
}

impl WatchConfig {
    /// Wait after `errors` failed polls in a row: doubles up to `max_backoff`.
    pub(crate) fn backoff(&self, errors: u32) -> Duration {
        self.pending_interval
            .saturating_mul(2u32.saturating_pow(errors.min(16)))
            .min(self.max_backoff)
    }
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            pending_interval: Duration::from_secs(180),
            settled_interval: Duration::from_secs(600),
            retry_interval: Duration::from_secs(900),
            max_backoff: Duration::from_secs(3600),
            max_prs_per_tick: 20,
            max_failed_runs: 4,
            max_failed_jobs: 6,
            log_tail_per_job: 64 * 1024,
            excerpt_per_step: 8 * 1024,
            total_excerpt_cap: 24 * 1024,
            max_error_lines: 30,
            comment_settle: Duration::from_secs(120),
            comment_max_wait: Duration::from_secs(900),
        }
    }
}
