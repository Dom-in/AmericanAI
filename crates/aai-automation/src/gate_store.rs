//! SQL for pre-check state, the model-run ledger and per-company caps
//! (migrations `0037_automation_health.sql`, `0094_automation_retries.sql`).
//!
//! Statements are constants; values travel as bind parameters. Read-then-write
//! sequences (backoff, cap admission) run in `BEGIN IMMEDIATE` transactions.

use crate::error::{AutomationError, AutomationResult};
use crate::health::{CheckHealth, CheckOutcome, MAX_ERROR_LEN, clip};
use crate::ids::{WorkflowId, WorkflowRunId};
use aai_core::id::CompanyId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

const SELECT_CHECK: &str =
    "SELECT cursor, consecutive_failures, backoff_until, last_checked_at, last_outcome, last_error
     FROM automation_check_state WHERE workflow_id = ?";
const CHECK_OK: &str = "INSERT INTO automation_check_state (workflow_id, consecutive_failures, last_checked_at, last_outcome, updated_at)
     VALUES (?, 0, ?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET consecutive_failures = 0, backoff_until = NULL, last_error = NULL,
         last_checked_at = excluded.last_checked_at, last_outcome = excluded.last_outcome, updated_at = excluded.updated_at";
const CHECK_FAILURES: &str =
    "SELECT consecutive_failures FROM automation_check_state WHERE workflow_id = ?";
const CHECK_FAILED: &str = "INSERT INTO automation_check_state (workflow_id, consecutive_failures, backoff_until, last_checked_at, last_outcome, last_error, updated_at)
     VALUES (?, ?, ?, ?, 'failed', ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET consecutive_failures = excluded.consecutive_failures, backoff_until = excluded.backoff_until,
         last_checked_at = excluded.last_checked_at, last_outcome = 'failed', last_error = excluded.last_error, updated_at = excluded.updated_at";
/// A cursor only moves forward in check time, so a slow older run finishing
/// last cannot undo a newer run's progress.
const COMMIT_CURSOR: &str = "INSERT INTO automation_check_state (workflow_id, cursor, cursor_checked_at, updated_at) VALUES (?, ?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET cursor = excluded.cursor, cursor_checked_at = excluded.cursor_checked_at, updated_at = excluded.updated_at
     WHERE automation_check_state.cursor_checked_at IS NULL OR automation_check_state.cursor_checked_at <= excluded.cursor_checked_at";
const RESET_CHECK: &str = "INSERT INTO automation_check_state (workflow_id, cursor, cursor_checked_at, updated_at) VALUES (?1, ?2, ?3, ?3)
     ON CONFLICT(workflow_id) DO UPDATE SET cursor = excluded.cursor, cursor_checked_at = excluded.cursor_checked_at,
         consecutive_failures = 0, backoff_until = NULL, last_checked_at = NULL, last_outcome = NULL, last_error = NULL, updated_at = excluded.updated_at";
const LEDGER_HAS: &str = "SELECT 1 FROM automation_model_runs WHERE run_id = ?";
/// Runs and automatic retries together: a retry may spend as much as a run.
const LEDGER_COUNT_WORKFLOW: &str =
    "SELECT (SELECT COUNT(*) FROM automation_model_runs WHERE workflow_id = ?1 AND started_at >= ?2)
          + (SELECT COUNT(*) FROM automation_model_retries WHERE workflow_id = ?1 AND started_at >= ?2)";
const LEDGER_COUNT_COMPANY: &str =
    "SELECT (SELECT COUNT(*) FROM automation_model_runs WHERE company_id = ?1 AND started_at >= ?2)
          + (SELECT COUNT(*) FROM automation_model_retries WHERE company_id = ?1 AND started_at >= ?2)";
const RETRY_HAS: &str =
    "SELECT 1 FROM automation_model_retries WHERE run_id = ? AND step_id = ? AND attempt = ?";
const RETRY_INSERT: &str = "INSERT INTO automation_model_retries (run_id, step_id, attempt, workflow_id, company_id, started_at) VALUES (?, ?, ?, ?, ?, ?)";
const RETRIES_OF_RUN: &str = "SELECT COUNT(*) FROM automation_model_retries WHERE run_id = ?";
const LEDGER_INSERT: &str = "INSERT INTO automation_model_runs (run_id, workflow_id, company_id, started_at) VALUES (?, ?, ?, ?)";
const COMPANY_CAP: &str =
    "SELECT max_model_runs_per_day FROM automation_company_limits WHERE company_id = ?";
const SET_COMPANY_CAP: &str = "INSERT INTO automation_company_limits (company_id, max_model_runs_per_day, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(company_id) DO UPDATE SET max_model_runs_per_day = excluded.max_model_runs_per_day, updated_at = excluded.updated_at";
const CLEAR_COMPANY_CAP: &str = "DELETE FROM automation_company_limits WHERE company_id = ?";

/// The pre-check state of one automation.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CheckState {
    pub cursor: Option<Value>,
    pub health: Option<CheckHealth>,
}

/// One model-run cap to apply when claiming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapScope {
    Automation,
    Company,
}

/// Result of asking to start a model run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelClaim {
    Granted,
    /// This run was counted before (it is being resumed).
    AlreadyGranted,
    Denied {
        scope: CapScope,
        used: u32,
        limit: u32,
    },
}

/// What a claim is for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ClaimFor<'a> {
    /// The run itself, once, before its first step.
    Run,
    /// One automatic retry of a step that may use a model.
    Retry { step: &'a str, attempt: u32 },
}

/// Limits to enforce for one claim. `enforce: false` (a person started the
/// run) counts the run without refusing it.
pub(crate) struct ClaimLimits {
    pub automation: Option<u32>,
    pub company: Option<(CompanyId, Option<u32>)>,
    pub since: DateTime<Utc>,
    pub enforce: bool,
}

/// Start a pre-check afresh from `cursor`. A run whose check was made before
/// `at` can no longer move it.
pub(crate) async fn reset_check(
    conn: &mut sqlx::SqliteConnection,
    wf: WorkflowId,
    cursor: Option<&Value>,
    at: DateTime<Utc>,
) -> AutomationResult<()> {
    let cursor = cursor.map(serde_json::to_string).transpose()?;
    sqlx::query(RESET_CHECK)
        .bind(wf.to_string())
        .bind(cursor)
        .bind(ts(at))
        .execute(conn)
        .await?;
    Ok(())
}

fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(if n < 0 { 0 } else { u32::MAX })
}

fn opt_ts(s: Option<String>) -> AutomationResult<Option<DateTime<Utc>>> {
    Ok(s.as_deref().map(parse_ts).transpose()?)
}

fn parse_outcome(s: Option<String>) -> AutomationResult<Option<CheckOutcome>> {
    s.map(|s| match s.as_str() {
        "found" => Ok(CheckOutcome::Found),
        "nothing_new" => Ok(CheckOutcome::NothingNew),
        "failed" => Ok(CheckOutcome::Failed),
        other => Err(AutomationError::Corrupt(format!(
            "unknown pre-check outcome '{other}'"
        ))),
    })
    .transpose()
}

#[derive(Clone)]
pub(crate) struct GateStore {
    pool: SqlitePool,
}

impl GateStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn check_state(&self, wf: WorkflowId) -> AutomationResult<CheckState> {
        let Some(r) = sqlx::query(SELECT_CHECK)
            .bind(wf.to_string())
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(CheckState::default());
        };
        let cursor: Option<String> = r.get("cursor");
        let last_checked_at = opt_ts(r.get("last_checked_at"))?;
        let health = match last_checked_at {
            None => None,
            Some(_) => Some(CheckHealth {
                last_checked_at,
                last_outcome: parse_outcome(r.get("last_outcome"))?,
                last_error: r.get("last_error"),
                consecutive_failures: small(r.get("consecutive_failures")),
                backoff_until: opt_ts(r.get("backoff_until"))?,
            }),
        };
        Ok(CheckState {
            cursor: cursor.as_deref().map(serde_json::from_str).transpose()?,
            health,
        })
    }

    /// The check worked (found something or nothing new): clear the backoff.
    pub async fn check_ok(
        &self,
        wf: WorkflowId,
        outcome: CheckOutcome,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        sqlx::query(CHECK_OK)
            .bind(wf.to_string())
            .bind(ts(at))
            .bind(outcome.as_str())
            .bind(ts(at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The check failed: count it and back off. Returns `(failures, backoff_until)`.
    pub async fn check_failed(
        &self,
        wf: WorkflowId,
        error: &str,
        at: DateTime<Utc>,
        backoff: impl Fn(u32) -> Duration,
    ) -> AutomationResult<(u32, DateTime<Utc>)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let previous: Option<i64> = sqlx::query(CHECK_FAILURES)
            .bind(wf.to_string())
            .fetch_optional(&mut *tx)
            .await?
            .map(|r| r.get(0));
        let failures = small(previous.unwrap_or(0)).saturating_add(1);
        let until = at
            .checked_add_signed(backoff(failures))
            .unwrap_or(at + Duration::hours(1));
        sqlx::query(CHECK_FAILED)
            .bind(wf.to_string())
            .bind(i64::from(failures))
            .bind(ts(until))
            .bind(ts(at))
            .bind(clip(error, MAX_ERROR_LEN))
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((failures, until))
    }

    /// Start checking afresh from `cursor` (`None`: the next check only looks).
    pub async fn set_baseline(
        &self,
        wf: WorkflowId,
        cursor: Option<&Value>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        let mut conn = self.pool.acquire().await?;
        reset_check(&mut conn, wf, cursor, at).await
    }

    /// Let a check that failed try again at its next time.
    pub async fn clear_backoff(&self, wf: WorkflowId, at: DateTime<Utc>) -> AutomationResult<()> {
        sqlx::query("UPDATE automation_check_state SET consecutive_failures = 0, backoff_until = NULL, updated_at = ? WHERE workflow_id = ?")
            .bind(ts(at))
            .bind(wf.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Store the cursor of a check whose run succeeded. A cursor from an
    /// older check than the stored one is ignored.
    pub async fn commit_cursor(
        &self,
        wf: WorkflowId,
        cursor: &Value,
        checked_at: DateTime<Utc>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        sqlx::query(COMMIT_CURSOR)
            .bind(wf.to_string())
            .bind(serde_json::to_string(cursor)?)
            .bind(ts(checked_at))
            .bind(ts(at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Count a model run or retry, unless an enforced cap is already reached. The
    /// count and the insert are one `BEGIN IMMEDIATE` transaction, so two
    /// runs cannot both take the last slot.
    pub async fn claim_model_run(
        &self,
        run: WorkflowRunId,
        what: ClaimFor<'_>,
        wf: WorkflowId,
        limits: &ClaimLimits,
        at: DateTime<Utc>,
    ) -> AutomationResult<ModelClaim> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let counted = match what {
            ClaimFor::Run => sqlx::query(LEDGER_HAS).bind(run.to_string()),
            ClaimFor::Retry { step, attempt } => sqlx::query(RETRY_HAS)
                .bind(run.to_string())
                .bind(step)
                .bind(i64::from(attempt)),
        };
        if counted.fetch_optional(&mut *tx).await?.is_some() {
            tx.rollback().await?;
            return Ok(ModelClaim::AlreadyGranted);
        }
        if limits.enforce {
            if let Some(limit) = limits.automation {
                let used: i64 = sqlx::query_scalar(LEDGER_COUNT_WORKFLOW)
                    .bind(wf.to_string())
                    .bind(ts(limits.since))
                    .fetch_one(&mut *tx)
                    .await?;
                if small(used) >= limit {
                    tx.rollback().await?;
                    return Ok(ModelClaim::Denied {
                        scope: CapScope::Automation,
                        used: small(used),
                        limit,
                    });
                }
            }
            if let Some((company, Some(limit))) = limits.company {
                let used: i64 = sqlx::query_scalar(LEDGER_COUNT_COMPANY)
                    .bind(company.to_string())
                    .bind(ts(limits.since))
                    .fetch_one(&mut *tx)
                    .await?;
                if small(used) >= limit {
                    tx.rollback().await?;
                    return Ok(ModelClaim::Denied {
                        scope: CapScope::Company,
                        used: small(used),
                        limit,
                    });
                }
            }
        }
        let insert = match what {
            ClaimFor::Run => sqlx::query(LEDGER_INSERT).bind(run.to_string()),
            ClaimFor::Retry { step, attempt } => sqlx::query(RETRY_INSERT)
                .bind(run.to_string())
                .bind(step)
                .bind(i64::from(attempt)),
        };
        insert
            .bind(wf.to_string())
            .bind(limits.company.map(|(c, _)| c.to_string()))
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(ModelClaim::Granted)
    }

    /// Automatic retries of model steps counted for one run.
    pub async fn model_retries_of_run(&self, run: WorkflowRunId) -> AutomationResult<u32> {
        let n: i64 = sqlx::query_scalar(RETRIES_OF_RUN)
            .bind(run.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(small(n))
    }

    pub async fn model_runs_of_workflow(
        &self,
        wf: WorkflowId,
        since: DateTime<Utc>,
    ) -> AutomationResult<u32> {
        let n: i64 = sqlx::query_scalar(LEDGER_COUNT_WORKFLOW)
            .bind(wf.to_string())
            .bind(ts(since))
            .fetch_one(&self.pool)
            .await?;
        Ok(small(n))
    }

    pub async fn model_runs_of_company(
        &self,
        company: CompanyId,
        since: DateTime<Utc>,
    ) -> AutomationResult<u32> {
        let n: i64 = sqlx::query_scalar(LEDGER_COUNT_COMPANY)
            .bind(company.to_string())
            .bind(ts(since))
            .fetch_one(&self.pool)
            .await?;
        Ok(small(n))
    }

    /// `None`: no row (the engine default applies); `Some(None)`: explicitly unlimited.
    pub async fn company_cap(&self, company: CompanyId) -> AutomationResult<Option<Option<u32>>> {
        let row: Option<Option<i64>> = sqlx::query_scalar(COMPANY_CAP)
            .bind(company.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|cap| cap.map(small)))
    }

    /// `cap: None` removes the company's own setting (the default applies again).
    pub async fn set_company_cap(
        &self,
        company: CompanyId,
        cap: Option<Option<u32>>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        match cap {
            None => {
                sqlx::query(CLEAR_COMPANY_CAP)
                    .bind(company.to_string())
                    .execute(&self.pool)
                    .await?;
            }
            Some(limit) => {
                sqlx::query(SET_COMPANY_CAP)
                    .bind(company.to_string())
                    .bind(limit.map(i64::from))
                    .bind(ts(at))
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "gate_store_tests.rs"]
mod tests;
