//! Reading the audit trail for the UI.

use super::log::{AuditLog, ROW_COLS, raw_from_row, record_from_raw};
use super::{AuditOutcome, AuditRecord, risk_str};
use crate::actor::ActorKind;
use crate::error::SecurityResult;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, RunId, TaskId};
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Filters for [`AuditLog::query`]. Every field is optional; set fields are
/// combined with AND.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuditQuery {
    /// `human`, `employee`, `system` or `device`.
    pub actor_kind: Option<String>,
    /// User, employee or device id.
    pub actor_id: Option<String>,
    /// Exact action name (`policy.change`), or a prefix ending in `.` or `*`
    /// (`auth.` / `auth.*` matches every `auth.` action).
    pub action: Option<String>,
    pub outcome: Option<AuditOutcome>,
    /// Entries of at least this risk. Entries without a risk never match.
    pub min_risk: Option<RiskLevel>,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    /// Inclusive lower bound.
    pub from: Option<DateTime<Utc>>,
    /// Exclusive upper bound.
    pub to: Option<DateTime<Utc>>,
    /// Case-insensitive substring searched in action, reason, resource id and
    /// details. A table scan: fine for interactive use on a local database.
    pub text: Option<String>,
    /// Return rows older than this sequence number (pagination cursor).
    pub before_seq: Option<i64>,
    /// Page size, 1 to 500. Default 100.
    pub limit: Option<i64>,
}

/// One page, newest first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditPage {
    pub entries: Vec<AuditRecord>,
    /// Pass as `before_seq` to get the next (older) page; `None` at the end.
    pub next_before_seq: Option<i64>,
}

fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn risk_rank(r: RiskLevel) -> i64 {
    match r {
        RiskLevel::Low => 0,
        RiskLevel::Medium => 1,
        RiskLevel::High => 2,
        RiskLevel::Critical => 3,
    }
}

impl AuditLog {
    /// A page of entries matching `q`, newest first.
    pub async fn query(&self, q: &AuditQuery) -> SecurityResult<AuditPage> {
        let limit = q.limit.unwrap_or(100).clamp(1, 500);
        let mut entries = self.fetch(q, limit + 1).await?;
        let more = entries.len() as i64 > limit;
        entries.truncate(limit as usize);
        let next_before_seq = if more {
            entries.last().map(|e| e.seq)
        } else {
            None
        };
        Ok(AuditPage {
            entries,
            next_before_seq,
        })
    }

    /// Up to `limit` matching entries, newest first, without paging metadata.
    pub(crate) async fn fetch(
        &self,
        q: &AuditQuery,
        limit: i64,
    ) -> SecurityResult<Vec<AuditRecord>> {
        // An unknown actor kind matches nothing rather than everything.
        let actor_kind = q
            .actor_kind
            .as_deref()
            .map(|k| ActorKind::parse(k).map(ActorKind::as_str).unwrap_or("?"));
        let (action_exact, action_prefix) =
            match q.action.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
                None => (None, None),
                Some(a) => match a
                    .strip_suffix('*')
                    .or_else(|| a.ends_with('.').then_some(a))
                {
                    Some(prefix) => (None, Some(format!("{}%", like_escape(prefix)))),
                    None => (Some(a.to_string()), None),
                },
            };
        let text = q
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| format!("%{}%", like_escape(t)));
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ROW_COLS} FROM security_audit
             WHERE (?1 IS NULL OR actor_kind = ?1)
               AND (?2 IS NULL OR actor_id = ?2)
               AND (?3 IS NULL OR action = ?3)
               AND (?4 IS NULL OR action LIKE ?4 ESCAPE '\\')
               AND (?5 IS NULL OR outcome = ?5)
               AND (?6 IS NULL OR (CASE risk WHEN '{low}' THEN 0 WHEN '{medium}' THEN 1 WHEN '{high}' THEN 2 WHEN '{critical}' THEN 3 END) >= ?6)
               AND (?7 IS NULL OR company_id = ?7)
               AND (?8 IS NULL OR task_id = ?8)
               AND (?9 IS NULL OR run_id = ?9)
               AND (?10 IS NULL OR at >= ?10)
               AND (?11 IS NULL OR at < ?11)
               AND (?12 IS NULL OR action LIKE ?12 ESCAPE '\\' OR reason LIKE ?12 ESCAPE '\\'
                    OR resource_id LIKE ?12 ESCAPE '\\' OR details LIKE ?12 ESCAPE '\\')
               AND (?13 IS NULL OR seq < ?13)
             ORDER BY seq DESC LIMIT ?14",
            low = risk_str(RiskLevel::Low),
            medium = risk_str(RiskLevel::Medium),
            high = risk_str(RiskLevel::High),
            critical = risk_str(RiskLevel::Critical),
        )))
        .bind(actor_kind)
        .bind(q.actor_id.as_deref())
        .bind(action_exact)
        .bind(action_prefix)
        .bind(q.outcome.map(AuditOutcome::as_str))
        .bind(q.min_risk.map(risk_rank))
        .bind(q.company_id.map(|c| c.to_string()))
        .bind(q.task_id.map(|t| t.to_string()))
        .bind(q.run_id.map(|r| r.to_string()))
        .bind(q.from.map(ts))
        .bind(q.to.map(ts))
        .bind(text)
        .bind(q.before_seq)
        .bind(limit.clamp(1, 100_000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| record_from_raw(raw_from_row(r)))
            .collect()
    }
}
