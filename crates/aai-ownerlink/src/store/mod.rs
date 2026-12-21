//! Persistence for the owner link (migration 0047). Every statement is a
//! constant with bound parameters; read-then-write sequences run in
//! `BEGIN IMMEDIATE`. Credentials are never stored here.

mod queue;

pub(crate) use queue::redeem_code;
pub use queue::{OutboxRow, PairingRow, TokenUse};

use crate::error::{LinkError, LinkResult};
use crate::model::{ChannelKind, LinkEvent};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

/// One row of `owner_link_channels`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelRow {
    pub enabled: bool,
    pub paused: bool,
    pub secret_ref: Option<String>,
    pub hash_salt: String,
    pub sender_chat_id: Option<String>,
    pub sender_user_id: Option<String>,
    pub sender_hash: Option<String>,
    pub paired_at: Option<DateTime<Utc>>,
    pub poll_offset: Option<i64>,
    pub last_error: Option<String>,
}

impl ChannelRow {
    pub fn is_paired(&self) -> bool {
        self.sender_chat_id.is_some() && self.sender_user_id.is_some()
    }
}

/// A stored event, for the desk UI and tests.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StoredEvent {
    pub kind: String,
    pub sender_hash: Option<String>,
    pub approval_id: Option<String>,
    pub detail: String,
    pub at: DateTime<Utc>,
}

const GET_CHANNEL: &str = "SELECT enabled, paused, secret_ref, hash_salt, sender_chat_id, sender_user_id, sender_hash, paired_at, poll_offset, last_error FROM owner_link_channels WHERE channel = ?";
const UPSERT_ENABLED: &str = "INSERT INTO owner_link_channels (channel, enabled, paused, secret_ref, hash_salt, updated_at) VALUES (?, 1, 0, ?, ?, ?) ON CONFLICT(channel) DO UPDATE SET enabled = 1, paused = 0, secret_ref = excluded.secret_ref, hash_salt = excluded.hash_salt, sender_chat_id = NULL, sender_user_id = NULL, sender_hash = NULL, paired_at = NULL, poll_offset = NULL, last_error = NULL, updated_at = excluded.updated_at";
const DELETE_CHANNEL: &str = "DELETE FROM owner_link_channels WHERE channel = ?";
const DELETE_PAIRING: &str = "DELETE FROM owner_link_pairing WHERE channel = ?";
const DELETE_TOKENS: &str = "DELETE FROM owner_link_tokens WHERE channel = ?";
const DELETE_OUTBOX: &str = "DELETE FROM owner_link_outbox WHERE channel = ?";
const SET_PAUSED: &str =
    "UPDATE owner_link_channels SET paused = ?, updated_at = ? WHERE channel = ?";
const SET_ERROR: &str =
    "UPDATE owner_link_channels SET last_error = ?, updated_at = ? WHERE channel = ?";
const SET_OFFSET: &str = "UPDATE owner_link_channels SET poll_offset = ? WHERE channel = ?";
const CLEAR_SENDER: &str = "UPDATE owner_link_channels SET sender_chat_id = NULL, sender_user_id = NULL, sender_hash = NULL, paired_at = NULL, updated_at = ? WHERE channel = ?";
const INSERT_EVENT: &str = "INSERT INTO owner_link_events (channel, kind, sender_hash, approval_id, detail, at) VALUES (?, ?, ?, ?, ?, ?)";
const PRUNE_STRANGER_EVENTS: &str = "DELETE FROM owner_link_events WHERE channel = ? AND kind IN ('ownerlink.rejected_sender', 'ownerlink.rejected_flood') AND at < ?";
const LIST_EVENTS: &str = "SELECT kind, sender_hash, approval_id, detail, at FROM owner_link_events WHERE channel = ? ORDER BY id DESC LIMIT ?";

fn opt_ts(s: Option<String>) -> LinkResult<Option<DateTime<Utc>>> {
    Ok(s.map(|s| parse_ts(&s)).transpose()?)
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn channel(&self, ch: ChannelKind) -> LinkResult<Option<ChannelRow>> {
        let row = sqlx::query(GET_CHANNEL)
            .bind(ch.as_str())
            .fetch_optional(&self.pool)
            .await?;
        let Some(r) = row else { return Ok(None) };
        Ok(Some(ChannelRow {
            enabled: r.try_get::<i64, _>("enabled")? != 0,
            paused: r.try_get::<i64, _>("paused")? != 0,
            secret_ref: r.try_get("secret_ref")?,
            hash_salt: r.try_get("hash_salt")?,
            sender_chat_id: r.try_get("sender_chat_id")?,
            sender_user_id: r.try_get("sender_user_id")?,
            sender_hash: r.try_get("sender_hash")?,
            paired_at: opt_ts(r.try_get("paired_at")?)?,
            poll_offset: r.try_get("poll_offset")?,
            last_error: r.try_get("last_error")?,
        }))
    }

    /// Enable (or re-enable with a new credential). Any earlier pairing,
    /// codes, tokens and queued messages are dropped: a new credential means
    /// pairing again.
    pub async fn enable(
        &self,
        ch: ChannelKind,
        secret_ref: &str,
        salt: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [DELETE_PAIRING, DELETE_TOKENS, DELETE_OUTBOX] {
            sqlx::query(q).bind(ch.as_str()).execute(&mut *tx).await?;
        }
        sqlx::query(UPSERT_ENABLED)
            .bind(ch.as_str())
            .bind(secret_ref)
            .bind(salt)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Remove the channel and everything pending on it. Events stay.
    pub async fn purge(&self, ch: ChannelKind) -> LinkResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [DELETE_PAIRING, DELETE_TOKENS, DELETE_OUTBOX, DELETE_CHANNEL] {
            sqlx::query(q).bind(ch.as_str()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_paused(
        &self,
        ch: ChannelKind,
        paused: bool,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        let done = sqlx::query(SET_PAUSED)
            .bind(i64::from(paused))
            .bind(ts(now))
            .bind(ch.as_str())
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(LinkError::NotSetUp);
        }
        Ok(())
    }

    pub async fn set_error(
        &self,
        ch: ChannelKind,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        sqlx::query(SET_ERROR)
            .bind(error)
            .bind(ts(now))
            .bind(ch.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_offset(&self, ch: ChannelKind, offset: i64) -> LinkResult<()> {
        sqlx::query(SET_OFFSET)
            .bind(offset)
            .bind(ch.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Unpair: forget the sender, drop codes, tokens and queued messages.
    pub async fn unpair(&self, ch: ChannelKind, now: DateTime<Utc>) -> LinkResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for q in [DELETE_PAIRING, DELETE_TOKENS, DELETE_OUTBOX] {
            sqlx::query(q).bind(ch.as_str()).execute(&mut *tx).await?;
        }
        sqlx::query(CLEAR_SENDER)
            .bind(ts(now))
            .bind(ch.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn record_event(&self, e: &LinkEvent) -> LinkResult<()> {
        sqlx::query(INSERT_EVENT)
            .bind(e.channel.as_str())
            .bind(e.kind)
            .bind(e.sender_hash.as_deref())
            .bind(e.approval_id.as_deref())
            .bind(&e.detail)
            .bind(ts(e.at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Drop events about unpaired senders older than `before`. Returns how
    /// many rows went. Other events (pairing, decisions, stops) are kept.
    pub async fn prune_stranger_events(
        &self,
        ch: ChannelKind,
        before: DateTime<Utc>,
    ) -> LinkResult<u64> {
        let done = sqlx::query(PRUNE_STRANGER_EVENTS)
            .bind(ch.as_str())
            .bind(ts(before))
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Newest first.
    pub async fn events(&self, ch: ChannelKind, limit: i64) -> LinkResult<Vec<StoredEvent>> {
        let rows = sqlx::query(LIST_EVENTS)
            .bind(ch.as_str())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok(StoredEvent {
                    kind: r.try_get("kind")?,
                    sender_hash: r.try_get("sender_hash")?,
                    approval_id: r.try_get("approval_id")?,
                    detail: r.try_get("detail")?,
                    at: parse_ts(r.try_get("at")?)?,
                })
            })
            .collect()
    }
}
