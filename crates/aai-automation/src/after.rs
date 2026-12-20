//! "Run after X succeeds" (migration `0094_automation_retries.sql`).
//!
//! An automation may follow one other automation of the same company. While
//! it does, its own trigger is set aside (it stays in the definition and
//! applies again when the link is removed). Each successful run of the
//! followed automation starts it once; a run that failed, was cancelled or
//! had nothing to report does not.
//!
//! Circles are refused when the link is made ([`check_link`]), counting
//! `automation.start` steps as links too. The engine's run-time chain guard
//! (`service/hooks.rs`) still applies on top.

use crate::error::{AutomationError, AutomationResult};
use crate::hooks::{MAX_HOOK_CHAIN, START_AUTOMATION};
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{StepKind, Workflow};
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

const GET: &str = "SELECT after_workflow_id FROM automation_after WHERE workflow_id = ?";
const ALL: &str = "SELECT workflow_id, after_workflow_id FROM automation_after";
const SET: &str = "INSERT INTO automation_after (workflow_id, after_workflow_id, since) VALUES (?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET after_workflow_id = excluded.after_workflow_id, since = excluded.since";
const CLEAR: &str = "DELETE FROM automation_after WHERE workflow_id = ?";
const RESTART: &str = "UPDATE automation_after SET since = ? WHERE workflow_id = ?";
const PENDING: &str = "SELECT a.workflow_id, r.id AS run_id
     FROM automation_after a
     JOIN automation_workflows w ON w.id = a.workflow_id AND w.enabled = 1 AND w.deleted_at IS NULL
     JOIN automation_runs r ON r.workflow_id = a.after_workflow_id AND r.status = 'succeeded'
          AND r.finished_at > a.since AND r.finished_at >= ?
     WHERE NOT EXISTS (SELECT 1 FROM automation_after_handled h
                       WHERE h.workflow_id = a.workflow_id AND h.source_run_id = r.id)
     ORDER BY r.finished_at, r.id, a.workflow_id";
const HANDLED: &str = "INSERT OR IGNORE INTO automation_after_handled (workflow_id, source_run_id, handled_at) VALUES (?, ?, ?)";
const PRUNE: &str = "DELETE FROM automation_after_handled WHERE handled_at < ?";

/// Why a link may not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkProblem {
    /// The two automations would start each other, directly or through others.
    Circle,
    /// More than [`MAX_HOOK_CHAIN`] automations in a row.
    TooLong,
}

/// Every "this one starts that one" pair: links plus `automation.start` steps.
pub(crate) fn edges(
    workflows: &[Workflow],
    links: &HashMap<WorkflowId, WorkflowId>,
) -> Vec<(WorkflowId, WorkflowId)> {
    let mut out: Vec<_> = links.iter().map(|(wf, after)| (*after, *wf)).collect();
    for wf in workflows {
        for step in &wf.spec.steps {
            if let StepKind::Action { action, .. } = &step.kind
                && action.kind == START_AUTOMATION
                && let Some(target) = action
                    .params
                    .get("workflow_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse().ok())
            {
                out.push((wf.id, target));
            }
        }
    }
    out
}

/// Automations in the longest chain leaving `from` (itself included), looking
/// at most `limit` deep. `step` says where an edge leads from a node.
fn depth(
    edges: &[(WorkflowId, WorkflowId)],
    from: WorkflowId,
    limit: usize,
    step: fn(&(WorkflowId, WorkflowId), WorkflowId) -> Option<WorkflowId>,
) -> usize {
    if limit <= 1 {
        return limit;
    }
    1 + edges
        .iter()
        .filter_map(|e| step(e, from))
        .map(|n| depth(edges, n, limit - 1, step))
        .max()
        .unwrap_or(0)
}

fn reaches(edges: &[(WorkflowId, WorkflowId)], from: WorkflowId, to: WorkflowId) -> bool {
    let mut seen = vec![from];
    let mut at = 0;
    while let Some(&node) = seen.get(at) {
        if node == to {
            return true;
        }
        at += 1;
        for (a, b) in edges {
            if *a == node && !seen.contains(b) {
                seen.push(*b);
            }
        }
    }
    false
}

/// Whether `follower` may run after `after`, given every other edge.
/// `edges` must not contain the follower's previous link.
pub fn check_link(
    edges: &[(WorkflowId, WorkflowId)],
    after: WorkflowId,
    follower: WorkflowId,
) -> Result<(), LinkProblem> {
    if reaches(edges, follower, after) {
        return Err(LinkProblem::Circle);
    }
    let limit = MAX_HOOK_CHAIN + 1;
    let before = depth(edges, after, limit, |(a, b), n| (*b == n).then_some(*a));
    let behind = depth(edges, follower, limit, |(a, b), n| (*a == n).then_some(*b));
    if before + behind > MAX_HOOK_CHAIN {
        return Err(LinkProblem::TooLong);
    }
    Ok(())
}

fn workflow_id(s: &str) -> AutomationResult<WorkflowId> {
    s.parse()
        .map_err(|_| AutomationError::Corrupt(format!("workflow id {s}")))
}

/// The links and which successful runs were already reacted to.
#[derive(Clone)]
pub(crate) struct AfterStore {
    pool: SqlitePool,
}

impl AfterStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, wf: WorkflowId) -> AutomationResult<Option<WorkflowId>> {
        let row: Option<String> = sqlx::query_scalar(GET)
            .bind(wf.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_deref().map(workflow_id).transpose()
    }

    /// Follower to followed, for every link.
    pub async fn all(&self) -> AutomationResult<HashMap<WorkflowId, WorkflowId>> {
        sqlx::query(ALL)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| {
                Ok((
                    workflow_id(r.get("workflow_id"))?,
                    workflow_id(r.get("after_workflow_id"))?,
                ))
            })
            .collect()
    }

    pub async fn set(
        &self,
        wf: WorkflowId,
        after: Option<WorkflowId>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        match after {
            Some(after) => {
                sqlx::query(SET)
                    .bind(wf.to_string())
                    .bind(after.to_string())
                    .bind(ts(at))
                    .execute(&self.pool)
                    .await?;
            }
            None => {
                sqlx::query(CLEAR)
                    .bind(wf.to_string())
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// Only successes after `at` count from now on (the follower was just
    /// switched on: time spent switched off is not missed work).
    pub async fn restart(&self, wf: WorkflowId, at: DateTime<Utc>) -> AutomationResult<()> {
        sqlx::query(RESTART)
            .bind(ts(at))
            .bind(wf.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Enabled followers and the successful runs, finished at or after
    /// `oldest`, they have not reacted to. Oldest success first.
    pub async fn pending(
        &self,
        oldest: DateTime<Utc>,
    ) -> AutomationResult<Vec<(WorkflowId, WorkflowRunId)>> {
        sqlx::query(PENDING)
            .bind(ts(oldest))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| {
                let run: String = r.get("run_id");
                Ok((
                    workflow_id(r.get("workflow_id"))?,
                    run.parse()
                        .map_err(|_| AutomationError::Corrupt(format!("run id {run}")))?,
                ))
            })
            .collect()
    }

    pub async fn mark_handled(
        &self,
        wf: WorkflowId,
        source: WorkflowRunId,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        sqlx::query(HANDLED)
            .bind(wf.to_string())
            .bind(source.to_string())
            .bind(ts(at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn prune(&self, before: DateTime<Utc>) -> AutomationResult<u64> {
        Ok(sqlx::query(PRUNE)
            .bind(ts(before))
            .execute(&self.pool)
            .await?
            .rows_affected())
    }
}

#[cfg(test)]
#[path = "after_tests.rs"]
mod tests;
