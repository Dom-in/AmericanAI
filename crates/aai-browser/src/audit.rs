//! Audit trail: one row per fetch or search attempt, whatever the outcome.

use crate::BrowserResult;
use crate::provenance::PolicyDecision;
use crate::types::{Scope, SessionId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditKind {
    Fetch,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Ok,
    CacheHit,
    /// Refused by policy (SSRF, domain rule, robots.txt, budget).
    Blocked,
    Error,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::CacheHit => "cache_hit",
            Self::Blocked => "blocked",
            Self::Error => "error",
        }
    }

    fn parse(s: &str) -> Result<Self, StorageError> {
        Ok(match s {
            "ok" => Self::Ok,
            "cache_hit" => Self::CacheHit,
            "blocked" => Self::Blocked,
            "error" => Self::Error,
            other => return Err(StorageError::Corrupt(format!("audit outcome {other:?}"))),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub id: String,
    pub at: DateTime<Utc>,
    pub kind: AuditKind,
    pub actor: String,
    pub scope: Scope,
    pub session_id: Option<SessionId>,
    /// The requested URL, or the search query.
    pub target: String,
    pub final_url: Option<String>,
    pub outcome: AuditOutcome,
    pub status: Option<u16>,
    pub bytes: u64,
    pub duration_ms: u64,
    pub decisions: Vec<PolicyDecision>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct AuditRepo {
    pool: SqlitePool,
}

const COLS: &str = "id, at, kind, actor, company_id, employee_id, session_id, target, final_url, outcome, status, bytes, duration_ms, decisions, error";

impl AuditRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, r: &AuditRecord) -> BrowserResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO browser_audit ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(&r.id)
        .bind(ts(r.at))
        .bind(match r.kind {
            AuditKind::Fetch => "fetch",
            AuditKind::Search => "search",
        })
        .bind(&r.actor)
        .bind(&r.scope.company_id)
        .bind(&r.scope.employee_id)
        .bind(r.session_id.map(|s| s.to_string()))
        .bind(&r.target)
        .bind(&r.final_url)
        .bind(r.outcome.as_str())
        .bind(r.status.map(i64::from))
        .bind(i64::try_from(r.bytes).unwrap_or(i64::MAX))
        .bind(i64::try_from(r.duration_ms).unwrap_or(i64::MAX))
        .bind(serde_json::to_string(&r.decisions)?)
        .bind(&r.error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent first.
    pub async fn recent(&self, limit: i64) -> BrowserResult<Vec<AuditRecord>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM browser_audit ORDER BY at DESC, id DESC LIMIT ?"
        )))
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }

    /// Oldest first.
    pub async fn for_session(&self, session_id: SessionId) -> BrowserResult<Vec<AuditRecord>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM browser_audit WHERE session_id=? ORDER BY at, id"
        )))
        .bind(session_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<AuditRecord, StorageError> {
    let kind: String = r.get("kind");
    let session: Option<String> = r.get("session_id");
    let status: Option<i64> = r.get("status");
    let outcome: String = r.get("outcome");
    Ok(AuditRecord {
        id: r.get("id"),
        at: parse_ts(r.get("at"))?,
        kind: match kind.as_str() {
            "fetch" => AuditKind::Fetch,
            "search" => AuditKind::Search,
            other => return Err(StorageError::Corrupt(format!("audit kind {other:?}"))),
        },
        actor: r.get("actor"),
        scope: Scope {
            company_id: r.get("company_id"),
            employee_id: r.get("employee_id"),
        },
        session_id: session
            .map(|s| {
                s.parse()
                    .map_err(|_| StorageError::Corrupt(format!("audit session id {s:?}")))
            })
            .transpose()?,
        target: r.get("target"),
        final_url: r.get("final_url"),
        outcome: AuditOutcome::parse(&outcome)?,
        status: status
            .map(|s| {
                u16::try_from(s).map_err(|_| StorageError::Corrupt(format!("audit status {s}")))
            })
            .transpose()?,
        bytes: u64::try_from(r.get::<i64, _>("bytes")).unwrap_or(0),
        duration_ms: u64::try_from(r.get::<i64, _>("duration_ms")).unwrap_or(0),
        decisions: serde_json::from_str(r.get("decisions"))?,
        error: r.get("error"),
    })
}
