//! Hub side: remote tasks and their leases.
//!
//! This is where "a task is never executed twice with both results counting"
//! is enforced. The rules:
//!
//! * A task has one monotonically increasing **fencing token**. Every lease is
//!   issued with a fresh, higher token.
//! * At most one lease per task is live (`offered` or `active`). A partial
//!   unique index makes the database itself refuse a second one.
//! * A result is accepted only by a single conditional `UPDATE` that requires
//!   the lease to be `active`, unexpired, owned by the sending device, and to
//!   carry the task's current token. Anything else is rejected; an exact
//!   repeat of an already accepted result is acknowledged again without
//!   changing anything (idempotent delivery).
//! * A lease that is not renewed in time is expired, the task returns to
//!   `pending`, and the next lease gets a higher token - so the previous
//!   holder, should it come back, is fenced off.
//!
//! Every multi-statement operation is a transaction whose first statement is a
//! write, so SQLite takes the write lock up front (no read-to-write upgrade
//! that could fail under concurrency).

use crate::clock::add_ms;
use crate::error::{BridgeError, BridgeResult};
use crate::protocol::{LeaseId, Requirements, TaskOutcome, TaskOutcomeStatus};
use aai_core::id::{DeviceId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::time::Duration;

/// `end_reason` of a lease whose result was accepted; duplicates are
/// recognised by it.
const RESULT_ACCEPTED: &str = "result accepted";

/// What happens to a task's lease when its node stops renewing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum DisconnectPolicy {
    /// The task stays with its node for as long as it takes; the lease has no
    /// time expiry. Only an explicit reassign, cancel or revoke ends it.
    Wait,
    /// The lease expires `lease_ttl + grace` after its last renewal and the
    /// task is offered again with a higher fencing token.
    Reassign { grace: Duration },
}

/// A unit of work handed to the Bridge by the hub application.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskSpec {
    pub task_id: TaskId,
    /// Opaque description passed to the node's `TaskExecutor`.
    pub payload: Value,
    pub requirements: Requirements,
    pub policy: DisconnectPolicy,
    /// Renewal window. The node renews on every heartbeat.
    pub lease_ttl: Duration,
    /// Let the hub pick an eligible node (and re-pick after expiry). With
    /// `false` the application assigns with `BridgeHub::assign_task`.
    pub auto_assign: bool,
}

impl TaskSpec {
    pub fn new(task_id: TaskId, payload: Value) -> Self {
        Self {
            task_id,
            payload,
            requirements: Requirements::default(),
            policy: DisconnectPolicy::Reassign {
                grace: Duration::from_secs(30),
            },
            lease_ttl: Duration::from_secs(60),
            auto_assign: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeTaskState {
    Pending,
    Leased,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Offered,
    Active,
    Completed,
    Failed,
    Canceled,
    Declined,
    Expired,
    Revoked,
    Released,
}

impl LeaseState {
    pub fn is_live(self) -> bool {
        matches!(self, Self::Offered | Self::Active)
    }
}

fn enum_str<T: Serialize>(v: &T) -> Result<String, StorageError> {
    match serde_json::to_value(v)? {
        Value::String(s) => Ok(s),
        other => Err(StorageError::Corrupt(format!(
            "enum did not serialise to a string: {other}"
        ))),
    }
}

fn enum_parse<T: serde::de::DeserializeOwned>(s: String) -> Result<T, StorageError> {
    Ok(serde_json::from_value(Value::String(s))?)
}

#[derive(Debug, Clone, PartialEq)]
pub struct BridgeTask {
    pub task_id: TaskId,
    pub state: BridgeTaskState,
    pub payload: Value,
    pub requirements: Requirements,
    pub policy: DisconnectPolicy,
    pub lease_ttl: Duration,
    pub auto_assign: bool,
    /// Last token issued for this task.
    pub fencing_token: u64,
    pub outcome: Option<TaskOutcome>,
    pub completed_by: Option<DeviceId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lease {
    pub lease_id: LeaseId,
    pub task_id: TaskId,
    pub device_id: DeviceId,
    pub fencing_token: u64,
    pub state: LeaseState,
    /// `None`: no time expiry (policy `wait`).
    pub expires_at: Option<DateTime<Utc>>,
    /// Milliseconds added on each renewal (`ttl + grace`).
    pub renew_ms: Option<u64>,
    pub status: Option<String>,
    pub progress: Option<f64>,
    pub end_reason: Option<String>,
    pub offered_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// Verdict on a delivered result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultDecision {
    /// First delivery with the current token: recorded.
    Accepted,
    /// Same lease delivered again after it was accepted: nothing changed.
    Duplicate,
    /// Token not current, lease expired, or not this device's lease.
    Rejected(String),
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

fn to_u64(v: i64, what: &str) -> Result<u64, StorageError> {
    u64::try_from(v).map_err(|_| StorageError::Corrupt(format!("negative {what}")))
}

fn token_param(token: u64) -> i64 {
    // A token that does not fit cannot exist in the table; -1 matches nothing.
    i64::try_from(token).unwrap_or(-1)
}

fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StorageError> {
    r.get::<Option<String>, _>(col)
        .map(|s| parse_ts(&s))
        .transpose()
}

fn task_from_row(r: &SqliteRow) -> Result<BridgeTask, StorageError> {
    let id: String = r.get("task_id");
    let policy: String = r.get("policy");
    let grace = Duration::from_millis(to_u64(r.get("grace_ms"), "grace")?);
    let outcome: Option<String> = r.get("outcome");
    let completed_by: Option<String> = r.get("completed_by");
    Ok(BridgeTask {
        task_id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("task id {id:?}")))?,
        state: enum_parse(r.get("state"))?,
        payload: serde_json::from_str(r.get("payload"))?,
        requirements: serde_json::from_str(r.get("requirements"))?,
        policy: match policy.as_str() {
            "wait" => DisconnectPolicy::Wait,
            "reassign" => DisconnectPolicy::Reassign { grace },
            _ => return Err(StorageError::Corrupt(format!("task policy {policy:?}"))),
        },
        lease_ttl: Duration::from_millis(to_u64(r.get("ttl_ms"), "ttl")?),
        auto_assign: r.get("auto_assign"),
        fencing_token: to_u64(r.get("fencing_token"), "fencing token")?,
        outcome: outcome.map(|s| serde_json::from_str(&s)).transpose()?,
        completed_by: completed_by
            .map(|s| {
                s.parse()
                    .map_err(|_| StorageError::Corrupt(format!("device id {s:?}")))
            })
            .transpose()?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

fn lease_from_row(r: &SqliteRow) -> Result<Lease, StorageError> {
    let lease: String = r.get("lease_id");
    let task: String = r.get("task_id");
    let device: String = r.get("device_id");
    Ok(Lease {
        lease_id: lease
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("lease id {lease:?}")))?,
        task_id: task
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("task id {task:?}")))?,
        device_id: device
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("device id {device:?}")))?,
        fencing_token: to_u64(r.get("fencing_token"), "fencing token")?,
        state: enum_parse(r.get("state"))?,
        expires_at: opt_ts(r, "expires_at")?,
        renew_ms: r
            .get::<Option<i64>, _>("renew_ms")
            .map(|v| to_u64(v, "renew window"))
            .transpose()?,
        status: r.get("status"),
        progress: r.get("progress"),
        end_reason: r.get("end_reason"),
        offered_at: parse_ts(r.get("offered_at"))?,
        accepted_at: opt_ts(r, "accepted_at")?,
        ended_at: opt_ts(r, "ended_at")?,
    })
}

const TASK_COLS: &str = "task_id, state, payload, requirements, policy, ttl_ms, grace_ms, auto_assign, fencing_token, outcome, completed_by, created_at, updated_at";
const LEASE_COLS: &str = "lease_id, task_id, device_id, fencing_token, state, expires_at, renew_ms, status, progress, end_reason, offered_at, accepted_at, ended_at";

#[derive(Clone)]
pub struct LeaseRepo {
    pool: SqlitePool,
}

impl LeaseRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Register a task as `pending`. The same task id cannot be submitted twice.
    pub async fn submit(&self, spec: &TaskSpec, now: DateTime<Utc>) -> BridgeResult<()> {
        if spec.lease_ttl.is_zero() {
            return Err(BridgeError::Invalid("lease_ttl must be positive".into()));
        }
        let (policy, grace) = match spec.policy {
            DisconnectPolicy::Wait => ("wait", Duration::ZERO),
            DisconnectPolicy::Reassign { grace } => ("reassign", grace),
        };
        let result = sqlx::query(
            "INSERT INTO bridge_tasks (task_id, state, payload, requirements, policy, ttl_ms, grace_ms, auto_assign, fencing_token, created_at, updated_at)
             VALUES (?, 'pending', ?, ?, ?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(spec.task_id.to_string())
        .bind(spec.payload.to_string())
        .bind(serde_json::to_string(&spec.requirements).map_err(StorageError::Json)?)
        .bind(policy)
        .bind(millis(spec.lease_ttl))
        .bind(millis(grace))
        .bind(spec.auto_assign)
        .bind(ts(now))
        .bind(ts(now))
        .execute(&self.pool)
        .await;
        match result {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(BridgeError::Conflict(
                format!("task {} was already submitted to the bridge", spec.task_id),
            )),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn task(&self, id: TaskId) -> BridgeResult<Option<BridgeTask>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TASK_COLS} FROM bridge_tasks WHERE task_id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(task_from_row).transpose()?)
    }

    pub async fn lease(&self, id: LeaseId) -> BridgeResult<Option<Lease>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LEASE_COLS} FROM bridge_leases WHERE lease_id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(lease_from_row).transpose()?)
    }

    /// The task's live lease, if any.
    pub async fn live_lease(&self, task: TaskId) -> BridgeResult<Option<Lease>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LEASE_COLS} FROM bridge_leases WHERE task_id = ? AND state IN ('offered', 'active')"
        )))
        .bind(task.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(lease_from_row).transpose()?)
    }

    /// All leases ever issued for a task, oldest first.
    pub async fn leases_for_task(&self, task: TaskId) -> BridgeResult<Vec<Lease>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LEASE_COLS} FROM bridge_leases WHERE task_id = ? ORDER BY fencing_token"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(lease_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn live_leases_for_device(&self, device: DeviceId) -> BridgeResult<Vec<Lease>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LEASE_COLS} FROM bridge_leases WHERE device_id = ? AND state IN ('offered', 'active') ORDER BY offered_at, lease_id"
        )))
        .bind(device.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(lease_from_row).collect::<Result<_, _>>()?)
    }

    /// Pending tasks the hub should place itself, oldest first.
    pub async fn pending_auto_tasks(&self, limit: u32) -> BridgeResult<Vec<BridgeTask>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TASK_COLS} FROM bridge_tasks WHERE state = 'pending' AND auto_assign = 1 ORDER BY created_at, task_id LIMIT ?"
        )))
        .bind(i64::from(limit.max(1)))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(task_from_row).collect::<Result<_, _>>()?)
    }

    /// Issue a lease for a pending task with the next fencing token.
    pub async fn grant(
        &self,
        task: TaskId,
        device: DeviceId,
        now: DateTime<Utc>,
    ) -> BridgeResult<(Lease, BridgeTask)> {
        self.grant_where(task, device, now, false).await
    }

    /// [`Self::grant`], unless `device` has already declined this task.
    ///
    /// Automatic placement must not ask a node again that said no. Checking
    /// the lease history beforehand is not enough: a decline can land between
    /// that read and the grant. Here the check and the grant are one write.
    pub async fn grant_unless_declined(
        &self,
        task: TaskId,
        device: DeviceId,
        now: DateTime<Utc>,
    ) -> BridgeResult<(Lease, BridgeTask)> {
        self.grant_where(task, device, now, true).await
    }

    async fn grant_where(
        &self,
        task: TaskId,
        device: DeviceId,
        now: DateTime<Utc>,
        unless_declined: bool,
    ) -> BridgeResult<(Lease, BridgeTask)> {
        let declined = if unless_declined {
            " AND NOT EXISTS (SELECT 1 FROM bridge_leases d
                 WHERE d.task_id = bridge_tasks.task_id AND d.device_id = ? AND d.state = 'declined')"
        } else {
            ""
        };
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let mut update = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE bridge_tasks SET fencing_token = fencing_token + 1, state = 'leased', updated_at = ?
             WHERE task_id = ? AND state = 'pending'{declined} RETURNING {TASK_COLS}"
        )))
        .bind(ts(now))
        .bind(task.to_string());
        if unless_declined {
            update = update.bind(device.to_string());
        }
        let row = update.fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            // Release the connection before querying the pool again.
            drop(tx);
            return Err(match self.task(task).await? {
                None => BridgeError::not_found("bridge task", task),
                Some(t) if t.state == BridgeTaskState::Pending => {
                    BridgeError::Conflict(format!("device {device} already declined task {task}"))
                }
                Some(t) => {
                    BridgeError::Conflict(format!("task {task} is {:?}, not pending", t.state))
                }
            });
        };
        let task_row = task_from_row(&row)?;
        let renew_ms = match task_row.policy {
            DisconnectPolicy::Wait => None,
            DisconnectPolicy::Reassign { grace } => Some(
                u64::try_from(task_row.lease_ttl.saturating_add(grace).as_millis())
                    .unwrap_or(u64::MAX),
            ),
        };
        let lease = Lease {
            lease_id: LeaseId::new(),
            task_id: task,
            device_id: device,
            fencing_token: task_row.fencing_token,
            state: LeaseState::Offered,
            expires_at: renew_ms.map(|ms| add_ms(now, ms)),
            renew_ms,
            status: None,
            progress: None,
            end_reason: None,
            offered_at: now,
            accepted_at: None,
            ended_at: None,
        };
        sqlx::query(
            "INSERT INTO bridge_leases (lease_id, task_id, device_id, fencing_token, state, expires_at, renew_ms, offered_at)
             VALUES (?, ?, ?, ?, 'offered', ?, ?, ?)",
        )
        .bind(lease.lease_id.to_string())
        .bind(task.to_string())
        .bind(device.to_string())
        .bind(i64::try_from(lease.fencing_token).unwrap_or(i64::MAX))
        .bind(lease.expires_at.map(ts))
        .bind(renew_ms.map(|v| i64::try_from(v).unwrap_or(i64::MAX)))
        .bind(ts(now))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((lease, task_row))
    }

    /// The node accepted an offer. Idempotent. Returns false when the lease is
    /// not (or no longer) this device's live lease.
    pub async fn accept(
        &self,
        lease: LeaseId,
        device: DeviceId,
        now: DateTime<Utc>,
    ) -> BridgeResult<bool> {
        let Some(current) = self.lease(lease).await? else {
            return Ok(false);
        };
        if current.device_id != device {
            return Ok(false);
        }
        if current.state == LeaseState::Active {
            return Ok(current.expires_at.is_none_or(|e| e > now));
        }
        let r = sqlx::query(
            "UPDATE bridge_leases SET state = 'active', accepted_at = ?1, expires_at = ?2
             WHERE lease_id = ?3 AND device_id = ?4 AND state = 'offered' AND (expires_at IS NULL OR expires_at > ?1)",
        )
        .bind(ts(now))
        .bind(current.renew_ms.map(|ms| ts(add_ms(now, ms))))
        .bind(lease.to_string())
        .bind(device.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Extend the given leases of `device`. Returns `(renewed, not valid)`;
    /// the second list is what the node must stop working on.
    pub async fn renew(
        &self,
        device: DeviceId,
        leases: &[LeaseId],
        now: DateTime<Utc>,
    ) -> BridgeResult<(Vec<LeaseId>, Vec<LeaseId>)> {
        let live = self.live_leases_for_device(device).await?;
        let (mut renewed, mut invalid) = (Vec::new(), Vec::new());
        for id in leases {
            let Some(current) = live
                .iter()
                .find(|l| l.lease_id == *id && l.state == LeaseState::Active)
            else {
                invalid.push(*id);
                continue;
            };
            let r = sqlx::query(
                "UPDATE bridge_leases SET expires_at = ?1
                 WHERE lease_id = ?2 AND device_id = ?3 AND state = 'active' AND (expires_at IS NULL OR expires_at > ?4)",
            )
            .bind(current.renew_ms.map(|ms| ts(add_ms(now, ms))))
            .bind(id.to_string())
            .bind(device.to_string())
            .bind(ts(now))
            .execute(&self.pool)
            .await?;
            if r.rows_affected() > 0 {
                renewed.push(*id);
            } else {
                invalid.push(*id);
            }
        }
        Ok((renewed, invalid))
    }

    /// Whether this exact lease is the task's current, unexpired, active lease.
    pub async fn is_current(
        &self,
        lease: LeaseId,
        device: DeviceId,
        token: u64,
        now: DateTime<Utc>,
    ) -> BridgeResult<bool> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM bridge_leases l JOIN bridge_tasks t ON t.task_id = l.task_id
             WHERE l.lease_id = ? AND l.device_id = ? AND l.fencing_token = ? AND l.state = 'active'
               AND t.fencing_token = l.fencing_token AND (l.expires_at IS NULL OR l.expires_at > ?)",
        )
        .bind(lease.to_string())
        .bind(device.to_string())
        .bind(token_param(token))
        .bind(ts(now))
        .fetch_one(&self.pool)
        .await?;
        Ok(n > 0)
    }

    /// Record status / progress reported under a current lease. Returns false
    /// (and records nothing) for a stale lease.
    pub async fn record_progress(
        &self,
        lease: LeaseId,
        device: DeviceId,
        token: u64,
        status: Option<&str>,
        progress: Option<f64>,
        now: DateTime<Utc>,
    ) -> BridgeResult<bool> {
        let r = sqlx::query(
            "UPDATE bridge_leases SET status = COALESCE(?, status), progress = COALESCE(?, progress)
             WHERE lease_id = ? AND device_id = ? AND fencing_token = ? AND state = 'active'
               AND (expires_at IS NULL OR expires_at > ?)
               AND fencing_token = (SELECT t.fencing_token FROM bridge_tasks t WHERE t.task_id = bridge_leases.task_id)",
        )
        .bind(status)
        .bind(progress)
        .bind(lease.to_string())
        .bind(device.to_string())
        .bind(token_param(token))
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Decide on a delivered result. See the module documentation.
    pub async fn complete(
        &self,
        lease: LeaseId,
        device: DeviceId,
        token: u64,
        outcome: &TaskOutcome,
        now: DateTime<Utc>,
    ) -> BridgeResult<ResultDecision> {
        let (lease_state, task_state) = match outcome.status {
            TaskOutcomeStatus::Completed => (LeaseState::Completed, BridgeTaskState::Completed),
            TaskOutcomeStatus::Failed => (LeaseState::Failed, BridgeTaskState::Failed),
            TaskOutcomeStatus::Canceled => (LeaseState::Canceled, BridgeTaskState::Cancelled),
        };
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let row = sqlx::query(
            "UPDATE bridge_leases SET state = ?1, ended_at = ?2, end_reason = ?6
             WHERE lease_id = ?3 AND device_id = ?4 AND fencing_token = ?5 AND state = 'active'
               AND (expires_at IS NULL OR expires_at > ?2)
               AND fencing_token = (SELECT t.fencing_token FROM bridge_tasks t WHERE t.task_id = bridge_leases.task_id)
             RETURNING task_id",
        )
        .bind(enum_str(&lease_state)?)
        .bind(ts(now))
        .bind(lease.to_string())
        .bind(device.to_string())
        .bind(token_param(token))
        .bind(RESULT_ACCEPTED)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = row {
            let task: String = row.get("task_id");
            sqlx::query("UPDATE bridge_tasks SET state = ?, outcome = ?, completed_by = ?, updated_at = ? WHERE task_id = ? AND state = 'leased'")
                .bind(enum_str(&task_state)?)
                .bind(serde_json::to_string(outcome).map_err(StorageError::Json)?)
                .bind(device.to_string())
                .bind(ts(now))
                .bind(task)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(ResultDecision::Accepted);
        }
        drop(tx);
        Ok(match self.lease(lease).await? {
            Some(l) if l.device_id != device => {
                ResultDecision::Rejected("lease belongs to another device".into())
            }
            Some(l) if l.fencing_token != token => {
                ResultDecision::Rejected("fencing token mismatch".into())
            }
            Some(l) if l.end_reason.as_deref() == Some(RESULT_ACCEPTED) => {
                ResultDecision::Duplicate
            }
            Some(l) if l.state == LeaseState::Active => {
                ResultDecision::Rejected("lease expired".into())
            }
            Some(l) => ResultDecision::Rejected(format!("lease is {}", enum_str(&l.state)?)),
            None => ResultDecision::Rejected("unknown lease".into()),
        })
    }

    /// End a live lease and put its task back to `pending`. `device`, when
    /// given, must own the lease. Returns the lease as it was ended, or `None`
    /// if it was not live.
    pub async fn end_live(
        &self,
        lease: LeaseId,
        device: Option<DeviceId>,
        new_state: LeaseState,
        reason: &str,
        now: DateTime<Utc>,
    ) -> BridgeResult<Option<Lease>> {
        if new_state.is_live() {
            return Err(BridgeError::Invalid(
                "a lease cannot be ended into a live state".into(),
            ));
        }
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE bridge_leases SET state = ?1, ended_at = ?2, end_reason = ?3
             WHERE lease_id = ?4 AND state IN ('offered', 'active') AND (?5 IS NULL OR device_id = ?5)
             RETURNING {LEASE_COLS}"
        )))
        .bind(enum_str(&new_state)?)
        .bind(ts(now))
        .bind(reason)
        .bind(lease.to_string())
        .bind(device.map(|d| d.to_string()))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let ended = lease_from_row(&row)?;
        sqlx::query("UPDATE bridge_tasks SET state = 'pending', updated_at = ? WHERE task_id = ? AND state = 'leased'")
            .bind(ts(now))
            .bind(ended.task_id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(ended))
    }

    /// Expire every live lease whose deadline has passed; their tasks return
    /// to `pending`.
    pub async fn expire_due(&self, now: DateTime<Utc>) -> BridgeResult<Vec<Lease>> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE bridge_leases SET state = 'expired', ended_at = ?1, end_reason = 'lease expired'
             WHERE state IN ('offered', 'active') AND expires_at IS NOT NULL AND expires_at <= ?1
             RETURNING {LEASE_COLS}"
        )))
        .bind(ts(now))
        .fetch_all(&mut *tx)
        .await?;
        let expired: Vec<Lease> = rows.iter().map(lease_from_row).collect::<Result<_, _>>()?;
        for lease in &expired {
            sqlx::query("UPDATE bridge_tasks SET state = 'pending', updated_at = ? WHERE task_id = ? AND state = 'leased'")
                .bind(ts(now))
                .bind(lease.task_id.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(expired)
    }

    /// Cancel a task that has not finished. Returns the live lease that was
    /// ended, so its holder can be told to stop.
    pub async fn cancel_task(
        &self,
        task: TaskId,
        now: DateTime<Utc>,
    ) -> BridgeResult<Option<Lease>> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let updated = sqlx::query("UPDATE bridge_tasks SET state = 'cancelled', updated_at = ? WHERE task_id = ? AND state IN ('pending', 'leased')")
            .bind(ts(now))
            .bind(task.to_string())
            .execute(&mut *tx)
            .await?;
        if updated.rows_affected() == 0 {
            drop(tx);
            return Err(match self.task(task).await? {
                None => BridgeError::not_found("bridge task", task),
                Some(t) => BridgeError::Conflict(format!("task {task} is already {:?}", t.state)),
            });
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE bridge_leases SET state = 'canceled', ended_at = ?, end_reason = 'task cancelled'
             WHERE task_id = ? AND state IN ('offered', 'active') RETURNING {LEASE_COLS}"
        )))
        .bind(ts(now))
        .bind(task.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row.as_ref().map(lease_from_row).transpose()?)
    }

    /// Make a failed or cancelled task pending again. The fencing token keeps
    /// growing, so results of earlier attempts stay rejected.
    pub async fn requeue(&self, task: TaskId, now: DateTime<Utc>) -> BridgeResult<bool> {
        let r = sqlx::query(
            "UPDATE bridge_tasks SET state = 'pending', outcome = NULL, completed_by = NULL, updated_at = ?
             WHERE task_id = ? AND state IN ('failed', 'cancelled')",
        )
        .bind(ts(now))
        .bind(task.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_storage::Db;
    use serde_json::json;

    struct Fx {
        repo: LeaseRepo,
        db: Db,
        t0: DateTime<Utc>,
        a: DeviceId,
        b: DeviceId,
    }

    async fn fx() -> Fx {
        let db = Db::open_in_memory().await.unwrap();
        Fx {
            repo: LeaseRepo::new(db.pool().clone()),
            db,
            t0: Utc::now(),
            a: DeviceId::new(),
            b: DeviceId::new(),
        }
    }

    fn spec() -> TaskSpec {
        TaskSpec {
            lease_ttl: Duration::from_secs(60),
            policy: DisconnectPolicy::Reassign {
                grace: Duration::from_secs(10),
            },
            ..TaskSpec::new(TaskId::new(), json!({"do": "build"}))
        }
    }

    fn at(f: &Fx, secs: u64) -> DateTime<Utc> {
        add_ms(f.t0, secs * 1000)
    }

    #[tokio::test]
    async fn happy_path_and_duplicate_delivery() {
        let f = fx().await;
        let s = spec();
        f.repo.submit(&s, f.t0).await.unwrap();
        assert!(matches!(
            f.repo.submit(&s, f.t0).await,
            Err(BridgeError::Conflict(_))
        ));
        let (lease, task) = f.repo.grant(s.task_id, f.a, f.t0).await.unwrap();
        assert_eq!((lease.fencing_token, task.fencing_token), (1, 1));
        assert_eq!(lease.expires_at, Some(at(&f, 70)));
        // A result before acceptance is not valid.
        let out = TaskOutcome::completed(json!({"ok": true}));
        assert!(matches!(
            f.repo
                .complete(lease.lease_id, f.a, 1, &out, f.t0)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        assert!(f.repo.accept(lease.lease_id, f.a, at(&f, 1)).await.unwrap());
        assert!(
            f.repo.accept(lease.lease_id, f.a, at(&f, 2)).await.unwrap(),
            "accept is idempotent"
        );
        assert!(!f.repo.accept(lease.lease_id, f.b, at(&f, 2)).await.unwrap());

        assert_eq!(
            f.repo
                .complete(lease.lease_id, f.a, 1, &out, at(&f, 5))
                .await
                .unwrap(),
            ResultDecision::Accepted
        );
        assert_eq!(
            f.repo
                .complete(lease.lease_id, f.a, 1, &out, at(&f, 6))
                .await
                .unwrap(),
            ResultDecision::Duplicate
        );
        // Much later, after the lease would have expired, the duplicate is still just a duplicate.
        assert_eq!(
            f.repo
                .complete(lease.lease_id, f.a, 1, &out, at(&f, 9999))
                .await
                .unwrap(),
            ResultDecision::Duplicate
        );
        let t = f.repo.task(s.task_id).await.unwrap().unwrap();
        assert_eq!(t.state, BridgeTaskState::Completed);
        assert_eq!(t.completed_by, Some(f.a));
        assert_eq!(t.outcome, Some(out));
        // A finished task cannot be leased again.
        assert!(matches!(
            f.repo.grant(s.task_id, f.b, at(&f, 7)).await,
            Err(BridgeError::Conflict(_))
        ));
        assert!(f.repo.expire_due(at(&f, 9999)).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn only_one_live_lease_per_task_even_if_application_logic_is_bypassed() {
        let f = fx().await;
        let s = spec();
        f.repo.submit(&s, f.t0).await.unwrap();
        let (lease, _) = f.repo.grant(s.task_id, f.a, f.t0).await.unwrap();
        assert!(matches!(
            f.repo.grant(s.task_id, f.b, f.t0).await,
            Err(BridgeError::Conflict(_))
        ));
        // Bypass the repository: the database itself refuses a second live lease.
        let direct = sqlx::query(
            "INSERT INTO bridge_leases (lease_id, task_id, device_id, fencing_token, state, offered_at) VALUES (?, ?, ?, 99, 'active', 'x')",
        )
        .bind(LeaseId::new().to_string())
        .bind(s.task_id.to_string())
        .bind(f.b.to_string())
        .execute(f.db.pool())
        .await;
        assert!(direct.is_err());
        assert_eq!(
            f.repo
                .live_lease(s.task_id)
                .await
                .unwrap()
                .unwrap()
                .lease_id,
            lease.lease_id
        );
    }

    #[tokio::test]
    async fn concurrent_grants_yield_exactly_one_lease() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("hub.db")).await.unwrap();
        let repo = LeaseRepo::new(db.pool().clone());
        let s = spec();
        let now = Utc::now();
        repo.submit(&s, now).await.unwrap();
        let mut handles = Vec::new();
        for _ in 0..12 {
            let repo = repo.clone();
            handles.push(tokio::spawn(async move {
                repo.grant(s.task_id, DeviceId::new(), now).await
            }));
        }
        let mut granted = 0;
        for h in handles {
            match h.await.unwrap() {
                Ok(_) => granted += 1,
                Err(BridgeError::Conflict(_)) => {}
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        assert_eq!(granted, 1);
        assert_eq!(repo.leases_for_task(s.task_id).await.unwrap().len(), 1);
        db.close().await;
    }

    #[tokio::test]
    async fn expiry_fences_off_the_old_holder() {
        let f = fx().await;
        let s = spec();
        f.repo.submit(&s, f.t0).await.unwrap();
        let (old, _) = f.repo.grant(s.task_id, f.a, f.t0).await.unwrap();
        assert!(f.repo.accept(old.lease_id, f.a, f.t0).await.unwrap());
        // Renewals push the deadline out.
        let (renewed, invalid) = f
            .repo
            .renew(f.a, &[old.lease_id], at(&f, 50))
            .await
            .unwrap();
        assert_eq!((renewed.len(), invalid.len()), (1, 0));
        assert!(f.repo.expire_due(at(&f, 100)).await.unwrap().is_empty());
        assert!(
            f.repo
                .is_current(old.lease_id, f.a, 1, at(&f, 100))
                .await
                .unwrap()
        );

        // Past the deadline (50 + 60 + 10) but before any expiry sweep ran:
        // renewal, progress and results are already refused.
        let late = at(&f, 121);
        assert_eq!(
            f.repo.renew(f.a, &[old.lease_id], late).await.unwrap().1,
            vec![old.lease_id]
        );
        assert!(
            !f.repo
                .record_progress(old.lease_id, f.a, 1, Some("WORKING"), None, late)
                .await
                .unwrap()
        );
        let out = TaskOutcome::completed(json!("late"));
        assert_eq!(
            f.repo
                .complete(old.lease_id, f.a, 1, &out, late)
                .await
                .unwrap(),
            ResultDecision::Rejected("lease expired".into())
        );

        let expired = f.repo.expire_due(late).await.unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(
            f.repo.task(s.task_id).await.unwrap().unwrap().state,
            BridgeTaskState::Pending
        );
        let (new, _) = f.repo.grant(s.task_id, f.b, late).await.unwrap();
        assert_eq!(new.fencing_token, 2);
        assert!(f.repo.accept(new.lease_id, f.b, late).await.unwrap());

        // The old holder comes back: everything it says is rejected...
        assert!(matches!(
            f.repo
                .complete(old.lease_id, f.a, 1, &out, late)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        assert!(!f.repo.accept(old.lease_id, f.a, late).await.unwrap());
        // ...including forged claims on the new lease or the new token.
        assert!(matches!(
            f.repo
                .complete(new.lease_id, f.a, 2, &out, late)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        assert!(matches!(
            f.repo
                .complete(old.lease_id, f.a, 2, &out, late)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        assert!(matches!(
            f.repo
                .complete(new.lease_id, f.b, 1, &out, late)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        // The current holder's result counts.
        let good = TaskOutcome::completed(json!("fresh"));
        assert_eq!(
            f.repo
                .complete(new.lease_id, f.b, 2, &good, late)
                .await
                .unwrap(),
            ResultDecision::Accepted
        );
        let t = f.repo.task(s.task_id).await.unwrap().unwrap();
        assert_eq!((t.completed_by, t.outcome), (Some(f.b), Some(good)));
    }

    #[tokio::test]
    async fn wait_policy_never_expires_but_can_be_taken_away() {
        let f = fx().await;
        let s = TaskSpec {
            policy: DisconnectPolicy::Wait,
            ..spec()
        };
        f.repo.submit(&s, f.t0).await.unwrap();
        let (lease, _) = f.repo.grant(s.task_id, f.a, f.t0).await.unwrap();
        assert_eq!(lease.expires_at, None);
        assert!(f.repo.accept(lease.lease_id, f.a, f.t0).await.unwrap());
        let far = at(&f, 86_400 * 30);
        assert!(f.repo.expire_due(far).await.unwrap().is_empty());
        assert!(
            f.repo
                .is_current(lease.lease_id, f.a, 1, far)
                .await
                .unwrap()
        );
        // Only the owner can release; an explicit revoke needs no owner.
        assert!(
            f.repo
                .end_live(lease.lease_id, Some(f.b), LeaseState::Released, "x", far)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            f.repo
                .end_live(lease.lease_id, None, LeaseState::Revoked, "reassigned", far)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            f.repo
                .end_live(lease.lease_id, None, LeaseState::Revoked, "again", far)
                .await
                .unwrap()
                .is_none()
        );
        let (next, _) = f.repo.grant(s.task_id, f.b, far).await.unwrap();
        assert_eq!(next.fencing_token, 2);
        let out = TaskOutcome::completed(json!(1));
        assert!(matches!(
            f.repo
                .complete(lease.lease_id, f.a, 1, &out, far)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
    }

    #[tokio::test]
    async fn decline_cancel_and_requeue() {
        let f = fx().await;
        let s = spec();
        f.repo.submit(&s, f.t0).await.unwrap();
        let (l1, _) = f.repo.grant(s.task_id, f.a, f.t0).await.unwrap();
        f.repo
            .end_live(
                l1.lease_id,
                Some(f.a),
                LeaseState::Declined,
                "no toolchain",
                f.t0,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(f.repo.pending_auto_tasks(10).await.unwrap().len(), 1);
        // Automatic placement does not ask the node that declined again.
        assert!(matches!(
            f.repo.grant_unless_declined(s.task_id, f.a, f.t0).await,
            Err(BridgeError::Conflict(_))
        ));
        assert_eq!(
            f.repo.task(s.task_id).await.unwrap().unwrap().state,
            BridgeTaskState::Pending
        );

        let (l2, _) = f
            .repo
            .grant_unless_declined(s.task_id, f.b, f.t0)
            .await
            .unwrap();
        assert!(f.repo.accept(l2.lease_id, f.b, f.t0).await.unwrap());
        let ended = f.repo.cancel_task(s.task_id, f.t0).await.unwrap().unwrap();
        assert_eq!(
            (ended.lease_id, ended.state),
            (l2.lease_id, LeaseState::Canceled)
        );
        assert!(matches!(
            f.repo.cancel_task(s.task_id, f.t0).await,
            Err(BridgeError::Conflict(_))
        ));
        // A result arriving after cancellation is rejected, not recorded.
        let out = TaskOutcome::completed(json!(1));
        assert!(matches!(
            f.repo
                .complete(l2.lease_id, f.b, 2, &out, f.t0)
                .await
                .unwrap(),
            ResultDecision::Rejected(_)
        ));
        assert_eq!(
            f.repo.task(s.task_id).await.unwrap().unwrap().state,
            BridgeTaskState::Cancelled
        );

        assert!(f.repo.requeue(s.task_id, f.t0).await.unwrap());
        let (l3, _) = f.repo.grant(s.task_id, f.b, f.t0).await.unwrap();
        assert_eq!(l3.fencing_token, 3);
        assert!(matches!(
            f.repo.cancel_task(TaskId::new(), f.t0).await,
            Err(BridgeError::NotFound { .. })
        ));
        assert!(matches!(
            f.repo.grant(TaskId::new(), f.a, f.t0).await,
            Err(BridgeError::NotFound { .. })
        ));
    }
}
