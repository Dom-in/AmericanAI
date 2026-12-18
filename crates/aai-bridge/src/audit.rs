//! Audit trail of security-relevant Bridge decisions (`bridge_audit`).
//!
//! Written for every pairing attempt, grant change, refused request, lease
//! grant / expiry / rejection and file transfer. Details are structured JSON
//! and never contain secrets or task payloads.

use crate::clock::Clock;
use crate::error::BridgeResult;
use aai_core::id::DeviceId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    Allowed,
    Denied,
    Info,
}

impl AuditOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub at: DateTime<Utc>,
    pub device_id: Option<DeviceId>,
    pub action: String,
    pub outcome: String,
    pub detail: Value,
}

#[derive(Clone)]
pub struct AuditLog {
    pool: SqlitePool,
    clock: Arc<dyn Clock>,
}

impl AuditLog {
    pub fn new(pool: SqlitePool, clock: Arc<dyn Clock>) -> Self {
        Self { pool, clock }
    }

    pub async fn record(
        &self,
        device: Option<DeviceId>,
        action: &str,
        outcome: AuditOutcome,
        detail: Value,
    ) -> BridgeResult<()> {
        tracing::info!(target: "aai_bridge::audit", device = ?device.map(|d| d.to_string()), action, outcome = outcome.as_str(), %detail);
        sqlx::query("INSERT INTO bridge_audit (id, at, device_id, action, outcome, detail) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(ts(self.clock.now()))
            .bind(device.map(|d| d.to_string()))
            .bind(action)
            .bind(outcome.as_str())
            .bind(detail.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Entries in insertion order, optionally only those of one action.
    pub async fn list(&self, action: Option<&str>, limit: i64) -> BridgeResult<Vec<AuditEntry>> {
        let rows = sqlx::query(
            "SELECT at, device_id, action, outcome, detail FROM bridge_audit
             WHERE (?1 IS NULL OR action = ?1) ORDER BY id LIMIT ?2",
        )
        .bind(action)
        .bind(limit.clamp(1, 10_000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let device: Option<String> = r.get("device_id");
                Ok(AuditEntry {
                    at: parse_ts(r.get("at"))?,
                    device_id: device
                        .map(|d| {
                            d.parse()
                                .map_err(|_| StorageError::Corrupt(format!("audit device id {d}")))
                        })
                        .transpose()?,
                    action: r.get("action"),
                    outcome: r.get("outcome"),
                    detail: serde_json::from_str(r.get("detail")).map_err(StorageError::Json)?,
                })
            })
            .collect::<Result<_, StorageError>>()
            .map_err(Into::into)
    }

    pub async fn count(&self, action: &str) -> BridgeResult<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM bridge_audit WHERE action = ?")
            .bind(action)
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }
}
