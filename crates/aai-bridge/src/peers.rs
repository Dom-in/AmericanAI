//! Paired devices (`bridge_peers`): pinned key, role, status, grants, and the
//! hub's latest knowledge about a node (models, resources).

use crate::error::{BridgeError, BridgeResult, PairingFailure};
use crate::grants::GrantSet;
use crate::identity::PublicKey;
use crate::resources::ResourceSnapshot;
use aai_core::id::DeviceId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// What the peer is to this installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerRole {
    /// The peer is a node; this installation is its hub.
    Node,
    /// The peer is a hub; this installation is one of its nodes.
    Hub,
}

impl PeerRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Hub => "hub",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerStatus {
    Active,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PeerRecord {
    pub device_id: DeviceId,
    pub public_key: PublicKey,
    pub name: String,
    pub role: PeerRole,
    pub status: PeerStatus,
    /// What this installation allows the peer to ask of it.
    pub grants: GrantSet,
    pub online: bool,
    pub paired_at: DateTime<Utc>,
    /// When the owner confirmed the pairing on this side (the check number was
    /// the same on both screens). Until then the peer is allowed nothing.
    pub confirmed_at: Option<DateTime<Utc>>,
    /// On a node: `ip:port` its hub was last given at.
    pub address: Option<String>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub models: Vec<Value>,
    pub resources: Option<ResourceSnapshot>,
    pub resources_at: Option<DateTime<Utc>>,
}

impl PeerRecord {
    /// Paired, confirmed on this side and not revoked.
    pub fn is_trusted(&self) -> bool {
        self.status == PeerStatus::Active && self.confirmed_at.is_some()
    }
}

const COLS: &str = "device_id, public_key, name, role, status, grants, online, paired_at, confirmed_at, address, revoked_at, last_seen_at, models, resources, resources_at";

#[derive(Clone)]
pub struct PeerRepo {
    pool: SqlitePool,
}

fn corrupt(what: &str, value: &str) -> StorageError {
    StorageError::Corrupt(format!("{what} {value:?}"))
}

fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StorageError> {
    r.get::<Option<String>, _>(col)
        .map(|s| parse_ts(&s))
        .transpose()
}

fn from_row(r: &SqliteRow) -> Result<PeerRecord, StorageError> {
    let id: String = r.get("device_id");
    let key: String = r.get("public_key");
    let role: String = r.get("role");
    let status: String = r.get("status");
    let resources: Option<String> = r.get("resources");
    Ok(PeerRecord {
        device_id: id.parse().map_err(|_| corrupt("peer device id", &id))?,
        public_key: PublicKey::from_hex(&key).map_err(|_| corrupt("peer public key", &key))?,
        name: r.get("name"),
        role: match role.as_str() {
            "node" => PeerRole::Node,
            "hub" => PeerRole::Hub,
            _ => return Err(corrupt("peer role", &role)),
        },
        status: match status.as_str() {
            "active" => PeerStatus::Active,
            "revoked" => PeerStatus::Revoked,
            _ => return Err(corrupt("peer status", &status)),
        },
        grants: serde_json::from_str(r.get("grants"))?,
        online: r.get("online"),
        paired_at: parse_ts(r.get("paired_at"))?,
        confirmed_at: opt_ts(r, "confirmed_at")?,
        address: r.get("address"),
        revoked_at: opt_ts(r, "revoked_at")?,
        last_seen_at: opt_ts(r, "last_seen_at")?,
        models: serde_json::from_str(r.get("models"))?,
        resources: resources.map(|s| serde_json::from_str(&s)).transpose()?,
        resources_at: opt_ts(r, "resources_at")?,
    })
}

impl PeerRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Store a newly paired peer. A device id or key that is already
    /// registered (active or revoked) is a pairing conflict, never an update.
    pub async fn insert(&self, p: &PeerRecord) -> BridgeResult<()> {
        let result = sqlx::query(
            "INSERT INTO bridge_peers (device_id, public_key, name, role, status, grants, online, paired_at, confirmed_at, address, models)
             VALUES (?, ?, ?, ?, 'active', ?, 0, ?, ?, ?, '[]')",
        )
        .bind(p.device_id.to_string())
        .bind(p.public_key.to_hex())
        .bind(&p.name)
        .bind(p.role.as_str())
        .bind(serde_json::to_string(&p.grants).map_err(StorageError::Json)?)
        .bind(ts(p.paired_at))
        .bind(p.confirmed_at.map(ts))
        .bind(&p.address)
        .execute(&self.pool)
        .await;
        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(BridgeError::Pairing(PairingFailure::DeviceConflict))
            }
            Err(e) => Err(e.into()),
        }
    }

    pub async fn get(&self, id: DeviceId) -> BridgeResult<Option<PeerRecord>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_peers WHERE device_id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(from_row).transpose()?)
    }

    pub async fn require(&self, id: DeviceId) -> BridgeResult<PeerRecord> {
        self.get(id)
            .await?
            .ok_or_else(|| BridgeError::not_found("bridge device", id))
    }

    pub async fn get_by_key(&self, key: &PublicKey) -> BridgeResult<Option<PeerRecord>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_peers WHERE public_key = ?"
        )))
        .bind(key.to_hex())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(from_row).transpose()?)
    }

    pub async fn list(&self, role: PeerRole) -> BridgeResult<Vec<PeerRecord>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM bridge_peers WHERE role = ? ORDER BY paired_at, device_id"
        )))
        .bind(role.as_str())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    pub async fn set_grants(&self, id: DeviceId, grants: &GrantSet) -> BridgeResult<bool> {
        let r = sqlx::query("UPDATE bridge_peers SET grants = ? WHERE device_id = ?")
            .bind(serde_json::to_string(grants).map_err(StorageError::Json)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// The owner confirmed the pairing. Returns false if the peer is unknown,
    /// revoked or already confirmed.
    pub async fn confirm(&self, id: DeviceId, now: DateTime<Utc>) -> BridgeResult<bool> {
        let r = sqlx::query("UPDATE bridge_peers SET confirmed_at = ? WHERE device_id = ? AND status = 'active' AND confirmed_at IS NULL")
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_address(&self, id: DeviceId, address: &str) -> BridgeResult<bool> {
        let r = sqlx::query("UPDATE bridge_peers SET address = ? WHERE device_id = ?")
            .bind(address)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Peers of `role` paired before `before` that nobody confirmed.
    pub async fn unconfirmed_since(
        &self,
        role: PeerRole,
        before: DateTime<Utc>,
    ) -> BridgeResult<Vec<DeviceId>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT device_id FROM bridge_peers WHERE role = ? AND confirmed_at IS NULL AND paired_at <= ?",
        )
        .bind(role.as_str())
        .bind(ts(before))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(id,)| Ok(id.parse().map_err(|_| corrupt("peer device id", &id))?))
            .collect()
    }

    /// Like [`Self::forget`], unless the peer was confirmed meanwhile.
    pub async fn forget_unconfirmed(&self, id: DeviceId) -> BridgeResult<bool> {
        let r =
            sqlx::query("DELETE FROM bridge_peers WHERE device_id = ? AND confirmed_at IS NULL")
                .bind(id.to_string())
                .execute(&self.pool)
                .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Mark revoked. Returns false if the peer was unknown or already revoked.
    pub async fn revoke(&self, id: DeviceId, now: DateTime<Utc>) -> BridgeResult<bool> {
        let r = sqlx::query("UPDATE bridge_peers SET status = 'revoked', revoked_at = ?, online = 0 WHERE device_id = ? AND status = 'active'")
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Remove the record entirely, so the device could be paired again.
    pub async fn forget(&self, id: DeviceId) -> BridgeResult<bool> {
        let r = sqlx::query("DELETE FROM bridge_peers WHERE device_id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_online(
        &self,
        id: DeviceId,
        online: bool,
        now: DateTime<Utc>,
    ) -> BridgeResult<()> {
        sqlx::query("UPDATE bridge_peers SET online = ?, last_seen_at = ? WHERE device_id = ?")
            .bind(online)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// At start-up nobody is connected yet, whatever the last run recorded.
    pub async fn set_all_offline(&self, role: PeerRole) -> BridgeResult<()> {
        sqlx::query("UPDATE bridge_peers SET online = 0 WHERE role = ?")
            .bind(role.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_models(&self, id: DeviceId, models: &[Value]) -> BridgeResult<()> {
        sqlx::query("UPDATE bridge_peers SET models = ? WHERE device_id = ?")
            .bind(serde_json::to_string(models).map_err(StorageError::Json)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Store the latest snapshot and append it to the history, keeping the
    /// newest `keep` entries per device.
    pub async fn record_resources(
        &self,
        id: DeviceId,
        snapshot: &ResourceSnapshot,
        now: DateTime<Utc>,
        keep: u32,
    ) -> BridgeResult<()> {
        let json = serde_json::to_string(snapshot).map_err(StorageError::Json)?;
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        sqlx::query("UPDATE bridge_peers SET resources = ?, resources_at = ? WHERE device_id = ?")
            .bind(&json)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO bridge_resource_history (device_id, at, snapshot) VALUES (?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(ts(now))
        .bind(&json)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM bridge_resource_history WHERE device_id = ?1 AND id NOT IN
             (SELECT id FROM bridge_resource_history WHERE device_id = ?1 ORDER BY id DESC LIMIT ?2)",
        )
        .bind(id.to_string())
        .bind(i64::from(keep.max(1)))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Newest first.
    pub async fn resource_history(
        &self,
        id: DeviceId,
        limit: u32,
    ) -> BridgeResult<Vec<(DateTime<Utc>, ResourceSnapshot)>> {
        let rows = sqlx::query("SELECT at, snapshot FROM bridge_resource_history WHERE device_id = ? ORDER BY id DESC LIMIT ?")
            .bind(id.to_string())
            .bind(i64::from(limit.max(1)))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    parse_ts(r.get("at"))?,
                    serde_json::from_str(r.get("snapshot"))?,
                ))
            })
            .collect::<Result<_, StorageError>>()
            .map_err(Into::into)
    }
}
