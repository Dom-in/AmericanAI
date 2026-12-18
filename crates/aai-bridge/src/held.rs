//! Node side: leases this device has accepted (`bridge_held_leases`).
//!
//! Persisted so that a node restart neither forgets work it promised to do nor
//! loses a finished result the hub has not acknowledged yet.

use crate::error::BridgeResult;
use crate::protocol::{LeaseId, LeaseOffer, Requirements, TaskOutcome};
use aai_core::id::{DeviceId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, PartialEq)]
pub struct HeldLease {
    pub lease_id: LeaseId,
    pub task_id: TaskId,
    pub hub_device_id: DeviceId,
    pub fencing_token: u64,
    /// Renewal window announced by the hub. `None`: no time expiry.
    pub ttl_ms: Option<u64>,
    pub requirements: Requirements,
    pub payload: Value,
    /// `Some` once the executor has finished; kept until the hub acknowledges.
    pub outcome: Option<TaskOutcome>,
    /// This node's own, conservative view of when the lease runs out.
    pub local_deadline: Option<DateTime<Utc>>,
    pub accepted_at: DateTime<Utc>,
}

impl HeldLease {
    pub fn from_offer(offer: &LeaseOffer, hub: DeviceId, now: DateTime<Utc>) -> Self {
        Self {
            lease_id: offer.lease_id,
            task_id: offer.task_id,
            hub_device_id: hub,
            fencing_token: offer.fencing_token,
            ttl_ms: offer.ttl_ms,
            requirements: offer.requirements.clone(),
            payload: offer.payload.clone(),
            outcome: None,
            local_deadline: offer.ttl_ms.map(|ttl| crate::clock::add_ms(now, ttl)),
            accepted_at: now,
        }
    }

    /// Whether the node may still act on the lease at `now` by its own clock.
    pub fn is_locally_valid(&self, now: DateTime<Utc>) -> bool {
        self.local_deadline.is_none_or(|d| d > now)
    }
}

#[derive(Clone)]
pub struct HeldRepo {
    pool: SqlitePool,
}

fn from_row(r: &SqliteRow) -> Result<HeldLease, StorageError> {
    let corrupt = |what: &str, v: &str| StorageError::Corrupt(format!("held lease {what} {v:?}"));
    let lease: String = r.get("lease_id");
    let task: String = r.get("task_id");
    let hub: String = r.get("hub_device_id");
    let outcome: Option<String> = r.get("outcome");
    let deadline: Option<String> = r.get("local_deadline");
    Ok(HeldLease {
        lease_id: lease.parse().map_err(|_| corrupt("id", &lease))?,
        task_id: task.parse().map_err(|_| corrupt("task id", &task))?,
        hub_device_id: hub.parse().map_err(|_| corrupt("hub id", &hub))?,
        fencing_token: u64::try_from(r.get::<i64, _>("fencing_token"))
            .map_err(|_| corrupt("token", "negative"))?,
        ttl_ms: r
            .get::<Option<i64>, _>("ttl_ms")
            .map(|v| u64::try_from(v).map_err(|_| corrupt("ttl", "negative")))
            .transpose()?,
        requirements: serde_json::from_str(r.get("requirements"))?,
        payload: serde_json::from_str(r.get("payload"))?,
        outcome: outcome.map(|s| serde_json::from_str(&s)).transpose()?,
        local_deadline: deadline.map(|s| parse_ts(&s)).transpose()?,
        accepted_at: parse_ts(r.get("accepted_at"))?,
    })
}

const COLS: &str = "lease_id, task_id, hub_device_id, fencing_token, ttl_ms, requirements, payload, outcome, local_deadline, accepted_at";

impl HeldRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Record an accepted lease. Accepting the same lease twice is a no-op.
    pub async fn insert(&self, h: &HeldLease) -> BridgeResult<bool> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO bridge_held_leases
             (lease_id, task_id, hub_device_id, fencing_token, ttl_ms, requirements, payload, state, local_deadline, accepted_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'running', ?, ?, ?)",
        )
        .bind(h.lease_id.to_string())
        .bind(h.task_id.to_string())
        .bind(h.hub_device_id.to_string())
        .bind(i64::try_from(h.fencing_token).unwrap_or(i64::MAX))
        .bind(h.ttl_ms.map(|v| i64::try_from(v).unwrap_or(i64::MAX)))
        .bind(serde_json::to_string(&h.requirements).map_err(StorageError::Json)?)
        .bind(h.payload.to_string())
        .bind(h.local_deadline.map(ts))
        .bind(ts(h.accepted_at))
        .bind(ts(h.accepted_at))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(&self, id: LeaseId) -> BridgeResult<Option<HeldLease>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_held_leases WHERE lease_id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(from_row).transpose()?)
    }

    pub async fn list(&self, hub: DeviceId) -> BridgeResult<Vec<HeldLease>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_held_leases WHERE hub_device_id = ? ORDER BY accepted_at, lease_id"
        )))
        .bind(hub.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    /// Every held lease, whichever hub it belongs to.
    pub async fn list_all(&self) -> BridgeResult<Vec<HeldLease>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_held_leases ORDER BY accepted_at, lease_id"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    pub async fn set_deadline(
        &self,
        id: LeaseId,
        deadline: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> BridgeResult<()> {
        sqlx::query(
            "UPDATE bridge_held_leases SET local_deadline = ?, updated_at = ? WHERE lease_id = ?",
        )
        .bind(deadline.map(ts))
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Store the executor's outcome. Returns false if the lease is no longer
    /// held (revoked meanwhile) or already has an outcome: the first one wins.
    pub async fn finish(
        &self,
        id: LeaseId,
        outcome: &TaskOutcome,
        now: DateTime<Utc>,
    ) -> BridgeResult<bool> {
        let r = sqlx::query("UPDATE bridge_held_leases SET state = 'finished', outcome = ?, updated_at = ? WHERE lease_id = ? AND state = 'running'")
            .bind(serde_json::to_string(outcome).map_err(StorageError::Json)?)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete(&self, id: LeaseId) -> BridgeResult<bool> {
        let r = sqlx::query("DELETE FROM bridge_held_leases WHERE lease_id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}
