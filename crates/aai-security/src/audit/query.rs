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

/// A value bound to the next `?` of [`AuditLog::fetch`]'s statement.
#[derive(Clone)]
enum Bind {
    Text(String),
    Int(i64),
}

fn risk_rank(r: RiskLevel) -> i64 {
    match r {
        RiskLevel::Low => 0,
        RiskLevel::Medium => 1,
        RiskLevel::High => 2,
        RiskLevel::Critical => 3,
    }
}

/// The statement for [`AuditLog::fetch`] and its values in `?` order; the
/// caller binds the limit last.
fn statement(q: &AuditQuery) -> (String, Vec<Bind>) {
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
    // Only the filters that are set become conditions, so SQLite can pick
    // the index that serves them: `(?n IS NULL OR col = ?n)` for every
    // filter defeats index selection. The statement is assembled from the
    // constant fragments below only; every value is bound, one per `?`.
    let mut clauses: Vec<String> = Vec::new();
    let mut binds: Vec<Bind> = Vec::new();
    let mut text_eq = |clause: &'static str, value: Option<String>| {
        if let Some(v) = value {
            clauses.push(clause.to_string());
            binds.push(Bind::Text(v));
        }
    };
    text_eq("actor_kind = ?", actor_kind.map(str::to_string));
    text_eq("actor_id = ?", q.actor_id.clone());
    text_eq("action = ?", action_exact);
    text_eq("action LIKE ? ESCAPE '\\'", action_prefix);
    text_eq("outcome = ?", q.outcome.map(|o| o.as_str().to_string()));
    text_eq("company_id = ?", q.company_id.map(|c| c.to_string()));
    text_eq("task_id = ?", q.task_id.map(|t| t.to_string()));
    text_eq("run_id = ?", q.run_id.map(|r| r.to_string()));
    text_eq("at >= ?", q.from.map(ts));
    text_eq("at < ?", q.to.map(ts));
    if let Some(t) = text {
        clauses.push(
            "(action LIKE ? ESCAPE '\\' OR reason LIKE ? ESCAPE '\\' \
             OR resource_id LIKE ? ESCAPE '\\' OR details LIKE ? ESCAPE '\\')"
                .to_string(),
        );
        binds.extend(std::iter::repeat_n(Bind::Text(t), 4));
    }
    if let Some(min) = q.min_risk {
        clauses.push(format!(
            "(CASE risk WHEN '{low}' THEN 0 WHEN '{medium}' THEN 1 WHEN '{high}' THEN 2 \
             WHEN '{critical}' THEN 3 END) >= ?",
            low = risk_str(RiskLevel::Low),
            medium = risk_str(RiskLevel::Medium),
            high = risk_str(RiskLevel::High),
            critical = risk_str(RiskLevel::Critical),
        ));
        binds.push(Bind::Int(risk_rank(min)));
    }
    if let Some(before) = q.before_seq {
        clauses.push("seq < ?".to_string());
        binds.push(Bind::Int(before));
    }
    let filter = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (
        format!("SELECT {ROW_COLS} FROM security_audit{filter} ORDER BY seq DESC LIMIT ?"),
        binds,
    )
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
        let (sql, binds) = statement(q);
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            query = match b {
                Bind::Text(s) => query.bind(s),
                Bind::Int(i) => query.bind(i),
            };
        }
        let rows = query
            .bind(limit.clamp(1, 100_000))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| record_from_raw(raw_from_row(r)?))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Row;

    async fn plan(q: &AuditQuery) -> String {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let (sql, binds) = statement(q);
        let mut query = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")));
        for b in binds {
            query = match b {
                Bind::Text(s) => query.bind(s),
                Bind::Int(i) => query.bind(i),
            };
        }
        query
            .bind(100_i64)
            .fetch_all(db.pool())
            .await
            .unwrap()
            .iter()
            .map(|r| r.get::<String, _>("detail"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn only_set_filters_become_conditions() {
        let (sql, binds) = statement(&AuditQuery::default());
        assert!(!sql.contains("WHERE"), "{sql}");
        assert!(binds.is_empty());
        let (sql, binds) = statement(&AuditQuery {
            text: Some("x".into()),
            min_risk: Some(RiskLevel::High),
            before_seq: Some(9),
            ..Default::default()
        });
        assert_eq!(sql.matches('?').count(), binds.len() + 1, "{sql}");
        assert!(!sql.contains("IS NULL"), "{sql}");
    }

    #[tokio::test]
    async fn a_set_filter_uses_its_index() {
        let company = CompanyId::new();
        let p = plan(&AuditQuery {
            company_id: Some(company),
            ..Default::default()
        })
        .await;
        assert!(p.contains("idx_security_audit_company"), "{p}");
        let p = plan(&AuditQuery {
            task_id: Some(TaskId::new()),
            ..Default::default()
        })
        .await;
        assert!(p.contains("idx_security_audit_task"), "{p}");
        let p = plan(&AuditQuery {
            action: Some("policy.change".into()),
            ..Default::default()
        })
        .await;
        assert!(p.contains("idx_security_audit_action"), "{p}");
        let p = plan(&AuditQuery {
            actor_kind: Some("human".into()),
            actor_id: Some("u1".into()),
            ..Default::default()
        })
        .await;
        assert!(p.contains("idx_security_audit_actor"), "{p}");
    }
}
