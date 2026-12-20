//! SQLite persistence for chief-of-staff proposals (migration 0040).
//! Read-then-write steps run in one `BEGIN IMMEDIATE` transaction, so two
//! drafts or two decisions cannot both pass the same check.

use super::*;
use crate::store::{corrupt, db_err, parse, parse_opt, time, time_opt};
use aai_core::{CoreError, CoreResult};
use aai_storage::ts;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// `?1` now, `?2` company (NULL for all).
const EXPIRE: &str = "UPDATE assistant_staff_proposals SET status = 'expired', decided_at = ?1 \
     WHERE status = 'pending' AND expires_at <= ?1 AND (?2 IS NULL OR company_id = ?2)";
/// Suggested tasks (`add_task`) and the other proposals are counted apart.
const COUNT_PENDING: &str = "SELECT COUNT(*) FROM assistant_staff_proposals \
     WHERE company_id = ? AND status = 'pending' AND (kind = 'add_task') = ?";
const COUNT_SINCE: &str = "SELECT COUNT(*) FROM assistant_staff_proposals \
     WHERE company_id = ? AND created_at >= ? AND (kind = 'add_task') = ?";
const COUNT_DUPLICATE: &str = "SELECT COUNT(*) FROM assistant_staff_proposals \
     WHERE company_id = ? AND dedupe_key = ? AND status = 'pending'";
const INSERT: &str = "INSERT INTO assistant_staff_proposals (id, company_id, kind, summary, action, \
     dedupe_key, reason, reason_source, drafted_by, status, created_at, expires_at, decided_at, \
     decided_by_user, decision_note, applied_at, apply_result, apply_note) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
const BY_ID: &str = "SELECT * FROM assistant_staff_proposals WHERE id = ?";
/// `?1` status (NULL for any), `?2` company (NULL for all), `?3` limit,
/// `?4` a JSON list of the only companies to show (NULL for all).
const LIST: &str = "SELECT * FROM assistant_staff_proposals \
     WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR company_id = ?2) \
     AND (?4 IS NULL OR company_id IN (SELECT value FROM json_each(?4))) \
     ORDER BY created_at DESC, id DESC LIMIT ?3";
const DECIDE: &str = "UPDATE assistant_staff_proposals \
     SET status = ?, decided_at = ?, decided_by_user = ?, decision_note = ? \
     WHERE id = ? AND status = 'pending'";
const MARK_EXPIRED: &str = "UPDATE assistant_staff_proposals SET status = 'expired', decided_at = ? \
     WHERE id = ? AND status = 'pending'";
const OUTCOME: &str = "UPDATE assistant_staff_proposals \
     SET applied_at = ?, apply_result = ?, apply_note = ? \
     WHERE id = ? AND status = 'accepted' AND applied_at IS NULL";

fn row(r: &SqliteRow) -> CoreResult<StaffProposal> {
    Ok(StaffProposal {
        id: parse("staff proposal id", r.get::<&str, _>("id"))?,
        company_id: parse("company id", r.get::<&str, _>("company_id"))?,
        kind: parse("staff proposal kind", r.get::<&str, _>("kind"))?,
        summary: r.get("summary"),
        action: serde_json::from_str(r.get::<&str, _>("action"))
            .map_err(|e| corrupt("staff proposal action", e))?,
        reason: r.get("reason"),
        reason_source: parse("reason source", r.get::<&str, _>("reason_source"))?,
        drafted_by: parse("staff drafter", r.get::<&str, _>("drafted_by"))?,
        status: parse("staff proposal status", r.get::<&str, _>("status"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
        expires_at: time(r.get::<&str, _>("expires_at"))?,
        decided_at: time_opt(r.get("decided_at"))?,
        decided_by_user: r.get("decided_by_user"),
        decision_note: r.get("decision_note"),
        applied_at: time_opt(r.get("applied_at"))?,
        apply_result: parse_opt("apply result", r.get("apply_result"))?,
        apply_note: r.get("apply_note"),
    })
}

/// Why a draft was not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DraftRefusal {
    TooManyPending(i64),
    TooManyToday(i64),
    Duplicate,
}

/// How a decision went.
pub(crate) enum Decided {
    Done(StaffProposal),
    /// It was no longer pending; the stored record.
    NotPending(StaffProposal),
    /// It had expired; now marked so.
    Expired,
}

pub(crate) struct DraftLimits {
    /// Count suggested tasks (true) or the other proposals (false).
    pub suggestion: bool,
    pub max_pending: i64,
    pub max_today: i64,
    pub day_ago: DateTime<Utc>,
}

#[derive(Clone)]
pub(crate) struct StaffStore {
    pool: SqlitePool,
}

impl StaffStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    async fn begin(&self) -> CoreResult<sqlx::Transaction<'static, sqlx::Sqlite>> {
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db_err)
    }

    /// Expire stale pending proposals (of one company, or all). Returns how many.
    pub async fn expire(&self, company: Option<CompanyId>, now: DateTime<Utc>) -> CoreResult<u64> {
        Ok(sqlx::query(EXPIRE)
            .bind(ts(now))
            .bind(company.map(|c| c.to_string()))
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected())
    }

    /// Store `p` unless a limit or a pending duplicate stands in the way.
    /// Stale proposals of the company are expired first, in the same
    /// transaction.
    pub async fn insert(
        &self,
        p: &StaffProposal,
        dedupe_key: &str,
        limits: &DraftLimits,
    ) -> CoreResult<Result<(), DraftRefusal>> {
        let company = p.company_id.to_string();
        let mut tx = self.begin().await?;
        sqlx::query(EXPIRE)
            .bind(ts(p.created_at))
            .bind(&company)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let pending: i64 = sqlx::query_scalar(COUNT_PENDING)
            .bind(&company)
            .bind(limits.suggestion)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let refusal = if pending >= limits.max_pending {
            Some(DraftRefusal::TooManyPending(pending))
        } else {
            let today: i64 = sqlx::query_scalar(COUNT_SINCE)
                .bind(&company)
                .bind(ts(limits.day_ago))
                .bind(limits.suggestion)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
            let duplicate: i64 = sqlx::query_scalar(COUNT_DUPLICATE)
                .bind(&company)
                .bind(dedupe_key)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
            if duplicate > 0 {
                Some(DraftRefusal::Duplicate)
            } else if today >= limits.max_today {
                Some(DraftRefusal::TooManyToday(today))
            } else {
                None
            }
        };
        if let Some(r) = refusal {
            // Keep the expiry sweep; nothing else was written.
            tx.commit().await.map_err(db_err)?;
            return Ok(Err(r));
        }
        sqlx::query(INSERT)
            .bind(p.id.to_string())
            .bind(&company)
            .bind(p.kind.as_str())
            .bind(&p.summary)
            .bind(serde_json::to_string(&p.action).map_err(|e| CoreError::Internal(e.to_string()))?)
            .bind(dedupe_key)
            .bind(&p.reason)
            .bind(p.reason_source.as_str())
            .bind(p.drafted_by.as_str())
            .bind(p.status.as_str())
            .bind(ts(p.created_at))
            .bind(ts(p.expires_at))
            .bind(p.decided_at.map(ts))
            .bind(&p.decided_by_user)
            .bind(&p.decision_note)
            .bind(p.applied_at.map(ts))
            .bind(p.apply_result.map(ApplyResult::as_str))
            .bind(&p.apply_note)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Ok(()))
    }

    pub async fn get(&self, id: StaffProposalId) -> CoreResult<Option<StaffProposal>> {
        sqlx::query(BY_ID)
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .as_ref()
            .map(row)
            .transpose()
    }

    /// `only`: leave out every other company, before the limit is applied.
    pub async fn list(
        &self,
        f: &StaffFilter,
        only: Option<&[CompanyId]>,
    ) -> CoreResult<Vec<StaffProposal>> {
        let only = only
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        let limit = if f.limit == 0 { 100 } else { f.limit.min(500) };
        sqlx::query(LIST)
            .bind(f.status.map(StaffProposalStatus::as_str))
            .bind(f.company.map(|c| c.to_string()))
            .bind(i64::from(limit))
            .bind(only)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
            .iter()
            .map(row)
            .collect()
    }

    /// Move a pending, unexpired proposal to `to` (accepted or rejected).
    pub async fn decide(
        &self,
        id: StaffProposalId,
        to: StaffProposalStatus,
        user: &str,
        note: Option<&str>,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<Decided>> {
        let mut tx = self.begin().await?;
        let Some(mut p) = sqlx::query(BY_ID)
            .bind(id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .as_ref()
            .map(row)
            .transpose()?
        else {
            return Ok(None);
        };
        if p.status != StaffProposalStatus::Pending {
            return Ok(Some(Decided::NotPending(p)));
        }
        if p.expires_at <= now {
            sqlx::query(MARK_EXPIRED)
                .bind(ts(now))
                .bind(id.to_string())
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            tx.commit().await.map_err(db_err)?;
            return Ok(Some(Decided::Expired));
        }
        let changed = sqlx::query(DECIDE)
            .bind(to.as_str())
            .bind(ts(now))
            .bind(user)
            .bind(note)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected();
        if changed != 1 {
            return Err(CoreError::Internal(
                "a pending proposal could not be decided inside its own transaction".into(),
            ));
        }
        tx.commit().await.map_err(db_err)?;
        p.status = to;
        p.decided_at = Some(now);
        p.decided_by_user = Some(user.to_string());
        p.decision_note = note.map(str::to_string);
        Ok(Some(Decided::Done(p)))
    }

    /// Record what the app did with an accepted proposal. False if it is not
    /// accepted or an outcome was already recorded.
    pub async fn outcome(
        &self,
        id: StaffProposalId,
        result: ApplyResult,
        note: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        Ok(sqlx::query(OUTCOME)
            .bind(ts(now))
            .bind(result.as_str())
            .bind(note)
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected()
            == 1)
    }
}
