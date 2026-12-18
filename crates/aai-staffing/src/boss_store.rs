//! Storage of boss proposals (`staffing_boss_proposals`).

use crate::boss::{BossProposal, ProposalStatus};
use crate::chain::Chain;
use crate::chain_store::insert_chain_version;
use crate::store::{ActingHuman, StaffingStore, corrupt, employee_col, opt_ts, stored_time};
use crate::{StaffingError, StaffingResult};
use aai_core::id::{CompanyId, EmployeeId};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

const BEGIN_IMMEDIATE: &str = "BEGIN IMMEDIATE";
const COUNT_REJECTED: &str = "SELECT COUNT(*) AS n FROM staffing_boss_proposals
     WHERE hire_id = ? AND status = 'rejected' AND counts_toward_limit = 1";
const SUPERSEDE_PENDING: &str = "UPDATE staffing_boss_proposals SET status = 'superseded'
     WHERE hire_id = ? AND status = 'pending'";
const CLEAR_COUNTS: &str = "UPDATE staffing_boss_proposals SET counts_toward_limit = 0
     WHERE hire_id = ? AND counts_toward_limit = 1";
const INSERT_PROPOSAL: &str = "INSERT INTO staffing_boss_proposals
       (id, company_id, boss_id, hire_id, chain, reason, status, problems, counts_toward_limit,
        chain_version, created_at, decided_by, decided_at, decision_note)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
const SELECT_PROPOSAL: &str =
    "SELECT id, company_id, boss_id, hire_id, chain, reason, status, problems,
            chain_version, created_at, decided_by, decided_at, decision_note
     FROM staffing_boss_proposals WHERE id = ?";
const SELECT_COMPANY_PROPOSALS: &str =
    "SELECT id, company_id, boss_id, hire_id, chain, reason, status, problems,
            chain_version, created_at, decided_by, decided_at, decision_note
     FROM staffing_boss_proposals WHERE company_id = ? ORDER BY seq DESC";
const SELECT_PROPOSAL_STATUS: &str =
    "SELECT status, hire_id, chain FROM staffing_boss_proposals WHERE id = ?";
const DECIDE_PROPOSAL: &str = "UPDATE staffing_boss_proposals
     SET status = ?, chain_version = ?, decided_by = ?, decided_at = ?, decision_note = ?
     WHERE id = ?";

/// What [`StaffingStore::insert_boss_proposal`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    /// Nothing written: the hire reached the retry limit.
    LimitReached,
    /// Written; `chain_version` is the chain saved with it, if any.
    Stored { chain_version: Option<i64> },
}

fn proposal_from_row(r: &SqliteRow) -> StaffingResult<BossProposal> {
    let status: String = r.try_get("status")?;
    let company: String = r.try_get("company_id")?;
    Ok(BossProposal {
        id: r.try_get("id")?,
        company_id: company
            .parse()
            .map_err(|_| corrupt("company id", &company))?,
        boss_id: employee_col(r.try_get("boss_id")?)?,
        hire_id: employee_col(r.try_get("hire_id")?)?,
        chain: serde_json::from_str(r.try_get("chain")?)?,
        reason: r.try_get("reason")?,
        status: ProposalStatus::parse(&status)
            .ok_or_else(|| corrupt("proposal status", &status))?,
        problems: serde_json::from_str(r.try_get("problems")?)?,
        chain_version: r.try_get("chain_version")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        decided_by: r.try_get("decided_by")?,
        decided_at: opt_ts(r.try_get("decided_at")?)?,
        decision_note: r.try_get("decision_note")?,
    })
}

impl StaffingStore {
    /// Rejected proposals for `hire` that count toward the retry limit.
    pub async fn rejected_count(&self, hire: EmployeeId) -> StaffingResult<u32> {
        let n: i64 = sqlx::query(COUNT_REJECTED)
            .bind(hire.to_string())
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?;
        u32::try_from(n).map_err(|_| corrupt("rejected count", &n.to_string()))
    }

    /// Record a proposal. Pending ones for the same hire become superseded;
    /// an applied one clears the hire's retry count. With `limit`, nothing is
    /// written when the hire already has that many counted rejections. With
    /// `apply`, the proposal's chain is saved as the hire's next version in
    /// the same transaction (auto within rules), so the record and the chain
    /// can never disagree.
    pub async fn insert_boss_proposal(
        &self,
        p: &BossProposal,
        limit: Option<u32>,
        apply: Option<(&ActingHuman, &str)>,
    ) -> StaffingResult<Recorded> {
        let hire = p.hire_id.to_string();
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        if let Some(max) = limit {
            let n: i64 = sqlx::query(COUNT_REJECTED)
                .bind(&hire)
                .fetch_one(&mut *tx)
                .await?
                .try_get("n")?;
            if n >= i64::from(max) {
                return Ok(Recorded::LimitReached);
            }
        }
        let mut chain_version = p.chain_version;
        if let Some((by, note)) = apply {
            let saved =
                insert_chain_version(&mut tx, &p.chain, None, by, note, None, p.created_at).await?;
            chain_version = Some(saved.version);
        }
        sqlx::query(SUPERSEDE_PENDING)
            .bind(&hire)
            .execute(&mut *tx)
            .await?;
        if matches!(p.status, ProposalStatus::Applied | ProposalStatus::Approved) {
            sqlx::query(CLEAR_COUNTS)
                .bind(&hire)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(INSERT_PROPOSAL)
            .bind(&p.id)
            .bind(p.company_id.to_string())
            .bind(p.boss_id.to_string())
            .bind(&hire)
            .bind(serde_json::to_string(&p.chain)?)
            .bind(&p.reason)
            .bind(p.status.as_str())
            .bind(serde_json::to_string(&p.problems)?)
            .bind(i64::from(p.status == ProposalStatus::Rejected))
            .bind(chain_version)
            .bind(ts(p.created_at))
            .bind(&p.decided_by)
            .bind(p.decided_at.map(ts))
            .bind(&p.decision_note)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Recorded::Stored { chain_version })
    }

    pub async fn boss_proposal(&self, id: &str) -> StaffingResult<Option<BossProposal>> {
        let row = sqlx::query(SELECT_PROPOSAL)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(proposal_from_row).transpose()
    }

    /// Newest first.
    pub async fn boss_proposals(&self, company: CompanyId) -> StaffingResult<Vec<BossProposal>> {
        let rows = sqlx::query(SELECT_COMPANY_PROPOSALS)
            .bind(company.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(proposal_from_row).collect()
    }

    /// Settle a pending proposal for `hire`: `Conflict` when it is no longer
    /// pending. Approving saves its chain as the hire's next version in the
    /// same transaction as the status check, so a proposal superseded or
    /// declined meanwhile is never applied. Returns the version written.
    pub async fn decide_boss_proposal(
        &self,
        id: &str,
        hire_id: EmployeeId,
        approve: bool,
        by: &ActingHuman,
        note: &str,
        now: DateTime<Utc>,
    ) -> StaffingResult<Option<i64>> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let row = sqlx::query(SELECT_PROPOSAL_STATUS)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StaffingError::NotFound(format!("boss proposal {id}")))?;
        let current: String = row.try_get("status")?;
        let hire: String = row.try_get("hire_id")?;
        if current != ProposalStatus::Pending.as_str() {
            return Err(StaffingError::Conflict(format!(
                "the proposal is {current}, not pending"
            )));
        }
        if hire != hire_id.to_string() {
            return Err(StaffingError::Invalid(
                "the proposal is for another employee".into(),
            ));
        }
        let (status, chain_version) = if approve {
            let chain: Chain = serde_json::from_str(row.try_get("chain")?)?;
            let save_note = format!("approved boss proposal {id}");
            let saved =
                insert_chain_version(&mut tx, &chain, None, by, &save_note, None, now).await?;
            (ProposalStatus::Approved, Some(saved.version))
        } else {
            (ProposalStatus::Declined, None)
        };
        sqlx::query(DECIDE_PROPOSAL)
            .bind(status.as_str())
            .bind(chain_version)
            .bind(&by.user_id)
            .bind(ts(stored_time(now)))
            .bind(note)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if status == ProposalStatus::Approved {
            sqlx::query(CLEAR_COUNTS)
                .bind(&hire)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(chain_version)
    }

    /// The owner lets the boss try again for `hire`.
    pub async fn reset_boss_retries(&self, hire: EmployeeId) -> StaffingResult<()> {
        sqlx::query(CLEAR_COUNTS)
            .bind(hire.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
