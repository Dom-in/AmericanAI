//! Measured review results per model (aai-staffing `ReviewStatsSource`),
//! from the app's own records only: never estimated, never imported.
//!
//! * A task's first review decision (a move out of reviewing or testing
//!   that was not made by the task's own assignee) counts for the model of
//!   the last successful request on that task before the decision.
//! * Accepted means the decision completed the task; every other decision
//!   on those tasks is a change request.
//! * Failures are agent runs that ended failed, counted for the model that
//!   was serving the run.

use crate::AppCore;
use aai_core::id::{AccountId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::Gateway;
use aai_staffing::{ModelKey, ModelReviewStats, ReviewSnapshot};
use aai_storage::Db;
use aai_storage::sqlx::{self, Row};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};

const DECISIONS: &str = "
SELECT h.task_id, h.to_status, h.at, h.actor, t.assignee_id,
       (SELECT u.account_id FROM model_usage u
         WHERE u.task_id = h.task_id AND u.success = 1 AND u.at <= h.at
         ORDER BY u.at DESC LIMIT 1) AS account_id,
       (SELECT u.model_id FROM model_usage u
         WHERE u.task_id = h.task_id AND u.success = 1 AND u.at <= h.at
         ORDER BY u.at DESC LIMIT 1) AS model_id
  FROM task_status_history h
  JOIN tasks t ON t.id = h.task_id
 WHERE h.from_status IN ('reviewing', 'testing')
   AND h.to_status IN ('completed', 'in_progress', 'assigned', 'ready')
 ORDER BY h.task_id, h.seq";

const FAILED_RUNS: &str = "
SELECT json_extract(state, '$.current_model.account_id') AS account_id,
       json_extract(state, '$.current_model.model_id') AS model_id,
       COUNT(*) AS failed
  FROM agent_runs
 WHERE status = 'failed' AND json_extract(state, '$.current_model.model_id') IS NOT NULL
 GROUP BY 1, 2";

fn storage(e: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(format!("review results could not be read: {e}"))
}

/// The decision was made by the employee who did the work (not a review).
fn by_assignee(actor_json: &str, assignee: Option<&str>) -> bool {
    let Some(assignee) = assignee.and_then(|a| a.parse::<EmployeeId>().ok()) else {
        return false;
    };
    serde_json::from_str::<aai_tasks::Actor>(actor_json)
        .ok()
        .and_then(aai_tasks::Actor::employee)
        == Some(assignee)
}

#[derive(Default)]
struct Tally {
    reviewed: u32,
    accepted: u32,
    change_requests: u32,
    failures: u32,
    since: Option<DateTime<Utc>>,
}

impl AppCore {
    /// Measured review results of every model that has any.
    pub async fn staffing_review_stats(&self) -> CoreResult<ReviewSnapshot> {
        review_stats_of(&self.db, &self.gateway).await
    }
}

/// The provider key (snake_case provider kind) of every gateway account.
async fn account_providers(gateway: &Gateway) -> CoreResult<HashMap<AccountId, String>> {
    Ok(gateway
        .accounts()
        .await?
        .into_iter()
        .filter_map(|a| {
            let p = serde_json::to_value(a.provider).ok()?;
            Some((a.id, p.as_str()?.to_string()))
        })
        .collect())
}

/// [`AppCore::staffing_review_stats`] from its sources.
pub(crate) async fn review_stats_of(db: &Db, gateway: &Gateway) -> CoreResult<ReviewSnapshot> {
    let providers = account_providers(gateway).await?;
    let key_of = |account: Option<String>, model: Option<String>| -> Option<ModelKey> {
        let account: AccountId = account?.parse().ok()?;
        Some(ModelKey::new(providers.get(&account)?.clone(), model?))
    };
    let mut tally: HashMap<ModelKey, Tally> = HashMap::new();
    let mut decided: HashSet<String> = HashSet::new();
    let rows = sqlx::query(DECISIONS)
        .fetch_all(db.pool())
        .await
        .map_err(storage)?;
    for r in rows {
        let task: String = r.try_get("task_id").map_err(storage)?;
        let actor: String = r.try_get("actor").map_err(storage)?;
        let assignee: Option<String> = r.try_get("assignee_id").map_err(storage)?;
        if by_assignee(&actor, assignee.as_deref()) {
            continue;
        }
        let Some(key) = key_of(
            r.try_get("account_id").map_err(storage)?,
            r.try_get("model_id").map_err(storage)?,
        ) else {
            continue;
        };
        let to: String = r.try_get("to_status").map_err(storage)?;
        let at: String = r.try_get("at").map_err(storage)?;
        let at = aai_storage::parse_ts(&at).ok();
        let accepted = to == "completed";
        let t = tally.entry(key).or_default();
        if decided.insert(task) {
            t.reviewed += 1;
            if accepted {
                t.accepted += 1;
            }
            if let Some(at) = at {
                t.since = Some(t.since.map_or(at, |s| s.min(at)));
            }
        }
        if !accepted {
            t.change_requests += 1;
        }
    }
    let rows = sqlx::query(FAILED_RUNS)
        .fetch_all(db.pool())
        .await
        .map_err(storage)?;
    for r in rows {
        let Some(key) = key_of(
            r.try_get("account_id").map_err(storage)?,
            r.try_get("model_id").map_err(storage)?,
        ) else {
            continue;
        };
        let failed: i64 = r.try_get("failed").map_err(storage)?;
        tally.entry(key).or_default().failures = u32::try_from(failed).unwrap_or(u32::MAX);
    }
    Ok(ReviewSnapshot::from_stats(tally.into_iter().map(
        |(model, t)| ModelReviewStats {
            model,
            reviewed: t.reviewed,
            accepted: t.accepted,
            change_requests: t.change_requests,
            failures: t.failures,
            since: t.since,
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::by_assignee;

    #[test]
    fn a_decision_by_the_assignee_is_not_a_review() {
        let id = aai_core::id::EmployeeId::new();
        let other = aai_core::id::EmployeeId::new().to_string();
        let actor = serde_json::to_string(&aai_tasks::Actor::Employee(id)).unwrap();
        let owner = serde_json::to_string(&aai_tasks::Actor::Owner).unwrap();
        assert!(by_assignee(&actor, Some(&id.to_string())));
        assert!(!by_assignee(&actor, Some(&other)));
        assert!(!by_assignee(&owner, Some(&id.to_string())));
        assert!(!by_assignee(&actor, None));
    }
}
