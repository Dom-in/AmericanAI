//! "Ask me when one run of this schedule would exceed $X" (migration
//! `0083_automation_cost_checks.sql`).
//!
//! An owner may give an automation a per-run cost limit. Before the first
//! step of a run that wakes a model, the engine asks the application's
//! [`RunCostEstimate`] for the most one run is expected to cost. When that
//! is above the limit, or when there is no estimate at all, the step waits
//! for an approval (`ApprovalSource::Cost`) on the same path as any other
//! held step. Nothing here ever approves: a run that waits stays waiting
//! until a person decides, and a rejection cancels it.
//!
//! One approval covers the whole run: later model steps of a run whose cost
//! was already approved are not held again. A step that also needs a risk
//! approval is held once, with both reasons in the prompt.

use crate::error::AutomationResult;
use crate::ids::WorkflowId;
use crate::model::{ApprovalSource, StepRun};
use aai_storage::ts;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

/// Largest limit accepted, in US dollars.
pub const MAX_LIMIT_USD: f64 = 100_000.0;

const GET: &str = "SELECT limit_micros FROM automation_cost_checks WHERE workflow_id = ?";
const SET: &str = "INSERT INTO automation_cost_checks (workflow_id, limit_micros, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET limit_micros = excluded.limit_micros, updated_at = excluded.updated_at";
const CLEAR: &str = "DELETE FROM automation_cost_checks WHERE workflow_id = ?";

/// The application's estimate of what one run of an automation costs.
#[async_trait]
pub trait RunCostEstimate: Send + Sync {
    /// The most one run is expected to cost, in US dollars, from recorded
    /// runs. `Ok(None)`: no estimate yet (no priced history).
    async fn per_run_high_usd(&self, workflow: WorkflowId) -> Result<Option<f64>, String>;
}

/// No estimates: every run of an automation with a limit waits for a person.
pub struct NoCostEstimate;

#[async_trait]
impl RunCostEstimate for NoCostEstimate {
    async fn per_run_high_usd(&self, _workflow: WorkflowId) -> Result<Option<f64>, String> {
        Ok(None)
    }
}

/// Dollars to whole micro-dollars; `None` for a limit that is not a
/// positive amount up to [`MAX_LIMIT_USD`].
pub fn limit_micros(usd: f64) -> Option<i64> {
    if !usd.is_finite() || usd <= 0.0 || usd > MAX_LIMIT_USD {
        return None;
    }
    // Bounded above, so the cast cannot overflow.
    let micros = (usd * 1_000_000.0).round() as i64;
    (micros > 0).then_some(micros)
}

fn usd(micros: i64) -> f64 {
    micros as f64 / 1_000_000.0
}

fn money(usd: f64) -> String {
    if usd < 0.01 && usd > 0.0 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

/// Why a run must wait for a person before it spends, or `None` when the
/// estimate is within the limit. Unknown and failed estimates wait too.
pub fn hold_prompt(
    workflow_name: &str,
    limit_usd: f64,
    estimate: &Result<Option<f64>, String>,
) -> Option<String> {
    let limit = money(limit_usd);
    match estimate {
        Ok(Some(high)) if *high <= limit_usd => None,
        Ok(Some(high)) => Some(format!(
            "\"{workflow_name}\" may cost up to {} for this run, above your limit of {limit}. It waits for you before it spends anything.",
            money(*high)
        )),
        Ok(None) => Some(format!(
            "\"{workflow_name}\" has no cost estimate yet, so it cannot be checked against your limit of {limit}. It waits for you before it spends anything."
        )),
        Err(e) => Some(format!(
            "The cost of \"{workflow_name}\" could not be estimated ({e}), so it cannot be checked against your limit of {limit}. It waits for you before it spends anything."
        )),
    }
}

/// Whether one of a run's steps already has an approved cost check.
pub(crate) fn cost_already_approved(steps: &[StepRun]) -> bool {
    steps.iter().any(|s| {
        s.approval.as_ref().is_some_and(|a| {
            a.source == ApprovalSource::Cost && a.decision.as_ref().is_some_and(|d| d.approved)
        })
    })
}

/// Limits per automation.
#[derive(Clone)]
pub(crate) struct CostCheckStore {
    pool: SqlitePool,
}

impl CostCheckStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The automation's limit in US dollars, when it has one.
    pub async fn limit(&self, workflow: WorkflowId) -> AutomationResult<Option<f64>> {
        let row: Option<i64> = sqlx::query_scalar(GET)
            .bind(workflow.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(usd))
    }

    /// `None` removes the limit.
    pub async fn set(
        &self,
        workflow: WorkflowId,
        micros: Option<i64>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        match micros {
            Some(m) => {
                sqlx::query(SET)
                    .bind(workflow.to_string())
                    .bind(m)
                    .bind(ts(at))
                    .execute(&self.pool)
                    .await?;
            }
            None => {
                sqlx::query(CLEAR)
                    .bind(workflow.to_string())
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "cost_check_tests.rs"]
mod tests;
