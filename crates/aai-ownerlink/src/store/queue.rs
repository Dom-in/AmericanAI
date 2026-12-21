//! Pairing codes, single-use button tokens and the outbox.

use super::Store;
use crate::crypto::ct_eq;
use crate::error::LinkResult;
use crate::model::{ChannelKind, PhoneVerdict};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq)]
pub struct PairingRow {
    pub expires_at: DateTime<Utc>,
    pub failed_attempts: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutboxRow {
    pub id: i64,
    pub kind: String,
    pub body: String,
    pub approval_id: Option<String>,
    pub approval_kind: Option<String>,
    pub phone_approvable: bool,
    pub attempts: i64,
    pub created_at: DateTime<Utc>,
}

/// Result of redeeming a button token.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenUse {
    Valid {
        approval_id: String,
        approval_kind: String,
        verdict: PhoneVerdict,
    },
    Unknown,
    AlreadyUsed,
    Expired,
    /// The token exists but the press came from a different message.
    WrongMessage,
}

const UPSERT_PAIRING: &str = "INSERT INTO owner_link_pairing (channel, code_hash, expires_at, failed_attempts, created_at) VALUES (?, ?, ?, 0, ?) ON CONFLICT(channel) DO UPDATE SET code_hash = excluded.code_hash, expires_at = excluded.expires_at, failed_attempts = 0, created_at = excluded.created_at";
const GET_PAIRING: &str =
    "SELECT code_hash, expires_at, failed_attempts FROM owner_link_pairing WHERE channel = ?";
const DELETE_PAIRING: &str = "DELETE FROM owner_link_pairing WHERE channel = ?";
const GET_ATTEMPTS: &str = "SELECT failed_attempts FROM owner_link_pairing WHERE channel = ?";
const BUMP_PAIRING: &str =
    "UPDATE owner_link_pairing SET failed_attempts = failed_attempts + 1 WHERE channel = ?";
const PAIR_SENDER: &str = "UPDATE owner_link_channels SET sender_chat_id = ?, sender_user_id = ?, sender_hash = ?, paired_at = ?, last_error = NULL, updated_at = ? WHERE channel = ? AND enabled = 1";
const DELETE_TOKENS: &str = "DELETE FROM owner_link_tokens WHERE channel = ?";
const DELETE_OUTBOX: &str = "DELETE FROM owner_link_outbox WHERE channel = ?";
const INSERT_TOKEN: &str = "INSERT INTO owner_link_tokens (token_hash, channel, approval_id, approval_kind, verdict, expires_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)";
const BIND_TOKEN: &str = "UPDATE owner_link_tokens SET message_ref = ? WHERE token_hash = ?";
const DELETE_TOKEN: &str = "DELETE FROM owner_link_tokens WHERE token_hash = ?";
const GET_TOKEN: &str = "SELECT approval_id, approval_kind, verdict, message_ref, expires_at, used_at FROM owner_link_tokens WHERE token_hash = ? AND channel = ?";
const USE_APPROVAL_TOKENS: &str =
    "UPDATE owner_link_tokens SET used_at = ? WHERE approval_id = ? AND used_at IS NULL";
const USE_ALL_TOKENS: &str =
    "UPDATE owner_link_tokens SET used_at = ? WHERE channel = ? AND used_at IS NULL";
const DROP_APPROVAL_OUTBOX: &str =
    "DELETE FROM owner_link_outbox WHERE approval_id = ? AND sent_at IS NULL";
const ENQUEUE: &str = "INSERT INTO owner_link_outbox (channel, kind, body, approval_id, approval_kind, phone_approvable, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)";
const PENDING: &str = "SELECT id, kind, body, approval_id, approval_kind, phone_approvable, attempts, created_at FROM owner_link_outbox WHERE channel = ? AND sent_at IS NULL ORDER BY id LIMIT ?";
const COUNT_PENDING: &str =
    "SELECT COUNT(*) FROM owner_link_outbox WHERE channel = ? AND sent_at IS NULL";
const MARK_SENT: &str = "UPDATE owner_link_outbox SET sent_at = ? WHERE id = ?";
const BUMP_ATTEMPT: &str =
    "UPDATE owner_link_outbox SET attempts = attempts + 1 WHERE id = ? RETURNING attempts";
const DROP_ITEM: &str = "DELETE FROM owner_link_outbox WHERE id = ?";
/// Whether the phone has, or is about to get, live buttons for an approval:
/// an unsent message about it, or an unused, unexpired token bound to a sent one.
const ON_PHONE: &str = "SELECT EXISTS (SELECT 1 FROM owner_link_outbox WHERE channel = ?1 AND approval_id = ?2 AND sent_at IS NULL) OR EXISTS (SELECT 1 FROM owner_link_tokens WHERE channel = ?1 AND approval_id = ?2 AND used_at IS NULL AND message_ref IS NOT NULL AND expires_at > ?3)";
/// When the phone was last told about an approval: a queued or sent message,
/// or a logged re-send or reminder whose message was dropped since.
const LAST_TOLD: &str = "SELECT MAX(at) FROM (SELECT COALESCE(sent_at, created_at) AS at FROM owner_link_outbox WHERE channel = ?1 AND approval_id = ?2 UNION ALL SELECT at FROM owner_link_events WHERE channel = ?1 AND approval_id = ?2 AND kind IN ('ownerlink.resent', 'ownerlink.reminded'))";

/// Use up the pairing code, inside the caller's transaction: it must still
/// exist, match and be unexpired. The one place a code is redeemed.
pub(crate) async fn redeem_code(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ch: ChannelKind,
    candidate_hash: &str,
    now: DateTime<Utc>,
) -> LinkResult<bool> {
    let row = sqlx::query(GET_PAIRING)
        .bind(ch.as_str())
        .fetch_optional(&mut **tx)
        .await?;
    let Some(r) = row else { return Ok(false) };
    let stored: String = r.try_get("code_hash")?;
    let expires = parse_ts(&r.try_get::<String, _>("expires_at")?)?;
    if !ct_eq(&stored, candidate_hash) || expires <= now {
        return Ok(false);
    }
    sqlx::query(DELETE_PAIRING)
        .bind(ch.as_str())
        .execute(&mut **tx)
        .await?;
    Ok(true)
}

impl Store {
    pub async fn start_pairing(
        &self,
        ch: ChannelKind,
        code_hash: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        sqlx::query(UPSERT_PAIRING)
            .bind(ch.as_str())
            .bind(code_hash)
            .bind(ts(expires_at))
            .bind(ts(now))
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn pairing(&self, ch: ChannelKind) -> LinkResult<Option<PairingRow>> {
        let row = sqlx::query(GET_PAIRING)
            .bind(ch.as_str())
            .fetch_optional(self.pool())
            .await?;
        let Some(r) = row else { return Ok(None) };
        Ok(Some(PairingRow {
            expires_at: parse_ts(&r.try_get::<String, _>("expires_at")?)?,
            failed_attempts: r.try_get("failed_attempts")?,
        }))
    }

    pub async fn clear_pairing(&self, ch: ChannelKind) -> LinkResult<()> {
        sqlx::query(DELETE_PAIRING)
            .bind(ch.as_str())
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Count a wrong code. Returns true when the code was burnt (too many tries).
    pub async fn pairing_failure(&self, ch: ChannelKind, max_attempts: i64) -> LinkResult<bool> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(BUMP_PAIRING)
            .bind(ch.as_str())
            .execute(&mut *tx)
            .await?;
        let attempts: Option<i64> = sqlx::query_scalar(GET_ATTEMPTS)
            .bind(ch.as_str())
            .fetch_optional(&mut *tx)
            .await?;
        let burnt = attempts.is_some_and(|a| a >= max_attempts);
        if burnt {
            sqlx::query(DELETE_PAIRING)
                .bind(ch.as_str())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(burnt)
    }

    /// Redeem a pairing code. In one transaction: the code must still exist,
    /// match and be unexpired; it is deleted, the sender replaces any earlier
    /// one, and every token and queued message of the old pairing is dropped.
    #[allow(clippy::too_many_arguments)]
    pub async fn complete_pairing(
        &self,
        ch: ChannelKind,
        candidate_hash: &str,
        chat_id: &str,
        user_id: &str,
        sender_hash: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        if !redeem_code(&mut tx, ch, candidate_hash, now).await? {
            return Ok(false);
        }
        for q in [DELETE_TOKENS, DELETE_OUTBOX] {
            sqlx::query(q).bind(ch.as_str()).execute(&mut *tx).await?;
        }
        let done = sqlx::query(PAIR_SENDER)
            .bind(chat_id)
            .bind(user_id)
            .bind(sender_hash)
            .bind(ts(now))
            .bind(ts(now))
            .bind(ch.as_str())
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() != 1 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_token(
        &self,
        ch: ChannelKind,
        token_hash: &str,
        approval_id: &str,
        approval_kind: &str,
        verdict: PhoneVerdict,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        sqlx::query(INSERT_TOKEN)
            .bind(token_hash)
            .bind(ch.as_str())
            .bind(approval_id)
            .bind(approval_kind)
            .bind(verdict.as_str())
            .bind(ts(expires_at))
            .bind(ts(now))
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn bind_token(&self, token_hash: &str, message_ref: &str) -> LinkResult<()> {
        sqlx::query(BIND_TOKEN)
            .bind(message_ref)
            .bind(token_hash)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn delete_token(&self, token_hash: &str) -> LinkResult<()> {
        sqlx::query(DELETE_TOKEN)
            .bind(token_hash)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Redeem a token: valid only once, before expiry, from the message it
    /// was sent on. Redeeming voids every other token of the same approval.
    pub async fn consume_token(
        &self,
        ch: ChannelKind,
        token_hash: &str,
        message_ref: Option<&str>,
        now: DateTime<Utc>,
    ) -> LinkResult<TokenUse> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(GET_TOKEN)
            .bind(token_hash)
            .bind(ch.as_str())
            .fetch_optional(&mut *tx)
            .await?;
        let Some(r) = row else {
            return Ok(TokenUse::Unknown);
        };
        if r.try_get::<Option<String>, _>("used_at")?.is_some() {
            return Ok(TokenUse::AlreadyUsed);
        }
        if parse_ts(&r.try_get::<String, _>("expires_at")?)? <= now {
            return Ok(TokenUse::Expired);
        }
        let bound: Option<String> = r.try_get("message_ref")?;
        if bound.is_none() || bound.as_deref() != message_ref {
            return Ok(TokenUse::WrongMessage);
        }
        let approval_id: String = r.try_get("approval_id")?;
        let approval_kind: String = r.try_get("approval_kind")?;
        let verdict = r.try_get::<String, _>("verdict")?;
        let Some(verdict) = PhoneVerdict::parse(&verdict) else {
            return Ok(TokenUse::Unknown);
        };
        sqlx::query(USE_APPROVAL_TOKENS)
            .bind(ts(now))
            .bind(&approval_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(TokenUse::Valid {
            approval_id,
            approval_kind,
            verdict,
        })
    }

    /// Whether a token is unused, unexpired and bound to a sent message.
    /// Reads only: nothing is used up.
    pub async fn live_token(
        &self,
        ch: ChannelKind,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let row = sqlx::query(GET_TOKEN)
            .bind(token_hash)
            .bind(ch.as_str())
            .fetch_optional(self.pool())
            .await?;
        let Some(r) = row else { return Ok(false) };
        let used = r.try_get::<Option<String>, _>("used_at")?.is_some();
        let bound = r.try_get::<Option<String>, _>("message_ref")?.is_some();
        let expires = parse_ts(&r.try_get::<String, _>("expires_at")?)?;
        Ok(!used && bound && expires > now)
    }

    /// The approval was decided elsewhere (or withdrawn): its buttons die and
    /// an unsent message about it is dropped.
    pub async fn void_approval(&self, approval_id: &str, now: DateTime<Utc>) -> LinkResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(USE_APPROVAL_TOKENS)
            .bind(ts(now))
            .bind(approval_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(DROP_APPROVAL_OUTBOX)
            .bind(approval_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The emergency stop engaged, from anywhere: every approval button and
    /// code of every channel dies, so none works again after a release.
    pub async fn void_every_channel(&self, now: DateTime<Utc>) -> LinkResult<()> {
        sqlx::query("UPDATE owner_link_tokens SET used_at = ? WHERE used_at IS NULL")
            .bind(ts(now))
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn void_all_tokens(&self, ch: ChannelKind, now: DateTime<Utc>) -> LinkResult<()> {
        sqlx::query(USE_ALL_TOKENS)
            .bind(ts(now))
            .bind(ch.as_str())
            .execute(self.pool())
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue(
        &self,
        ch: ChannelKind,
        kind: &str,
        body: &str,
        approval_id: Option<&str>,
        approval_kind: Option<&str>,
        phone_approvable: bool,
        now: DateTime<Utc>,
    ) -> LinkResult<()> {
        sqlx::query(ENQUEUE)
            .bind(ch.as_str())
            .bind(kind)
            .bind(body)
            .bind(approval_id)
            .bind(approval_kind)
            .bind(i64::from(phone_approvable))
            .bind(ts(now))
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn pending(&self, ch: ChannelKind, limit: i64) -> LinkResult<Vec<OutboxRow>> {
        let rows = sqlx::query(PENDING)
            .bind(ch.as_str())
            .bind(limit)
            .fetch_all(self.pool())
            .await?;
        rows.iter()
            .map(|r| {
                Ok(OutboxRow {
                    id: r.try_get("id")?,
                    kind: r.try_get("kind")?,
                    body: r.try_get("body")?,
                    approval_id: r.try_get("approval_id")?,
                    approval_kind: r.try_get("approval_kind")?,
                    phone_approvable: r.try_get::<i64, _>("phone_approvable")? != 0,
                    attempts: r.try_get("attempts")?,
                    created_at: parse_ts(&r.try_get::<String, _>("created_at")?)?,
                })
            })
            .collect()
    }

    pub async fn count_pending(&self, ch: ChannelKind) -> LinkResult<i64> {
        Ok(sqlx::query_scalar(COUNT_PENDING)
            .bind(ch.as_str())
            .fetch_one(self.pool())
            .await?)
    }

    pub async fn mark_sent(&self, id: i64, now: DateTime<Utc>) -> LinkResult<()> {
        sqlx::query(MARK_SENT)
            .bind(ts(now))
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn bump_attempt(&self, id: i64) -> LinkResult<i64> {
        Ok(sqlx::query_scalar(BUMP_ATTEMPT)
            .bind(id)
            .fetch_one(self.pool())
            .await?)
    }

    pub async fn drop_item(&self, id: i64) -> LinkResult<()> {
        sqlx::query(DROP_ITEM).bind(id).execute(self.pool()).await?;
        Ok(())
    }

    /// Whether `approval_id` already has a queued message or live buttons on
    /// the phone (timestamps are fixed-width UTC, so they compare as text).
    pub async fn approval_on_phone(
        &self,
        ch: ChannelKind,
        approval_id: &str,
        now: DateTime<Utc>,
    ) -> LinkResult<bool> {
        let on: i64 = sqlx::query_scalar(ON_PHONE)
            .bind(ch.as_str())
            .bind(approval_id)
            .bind(ts(now))
            .fetch_one(self.pool())
            .await?;
        Ok(on != 0)
    }

    /// When the phone was last told about `approval_id`, if ever.
    pub async fn last_told(
        &self,
        ch: ChannelKind,
        approval_id: &str,
    ) -> LinkResult<Option<DateTime<Utc>>> {
        let at: Option<String> = sqlx::query_scalar(LAST_TOLD)
            .bind(ch.as_str())
            .bind(approval_id)
            .fetch_one(self.pool())
            .await?;
        Ok(at.map(|s| parse_ts(&s)).transpose()?)
    }
}
