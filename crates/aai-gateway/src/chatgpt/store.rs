//! What the database keeps about a ChatGPT plan account. No token, ever.

use super::PLAN_SCOPE;
use aai_core::id::AccountId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRecord {
    pub account_id: AccountId,
    /// Issued by OpenAI to this app for this user; not a secret.
    pub client_id: String,
    pub subject: String,
    pub email: Option<String>,
    pub scopes: Vec<String>,
    /// The owner allowed employees to use the plan when working on their own.
    pub background_use: bool,
    pub welcome_seen: bool,
    pub connected_at: DateTime<Utc>,
}

impl PlanRecord {
    /// The user allowed this app to use their ChatGPT plan.
    pub fn plan_allowed(&self) -> bool {
        self.scopes.iter().any(|s| s == PLAN_SCOPE)
    }
}

#[derive(Clone)]
pub(super) struct PlanStore {
    pool: SqlitePool,
}

impl PlanStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Insert, or update after a new sign-in to the same account. The owner's
    /// choices (background use, welcome seen) are kept on update.
    pub async fn save(&self, r: &PlanRecord) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO chatgpt_plan_accounts
               (account_id, client_id, subject, email, scopes, background_use, welcome_seen, connected_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT(account_id) DO UPDATE SET
               email=excluded.email, scopes=excluded.scopes,
               connected_at=excluded.connected_at, updated_at=excluded.updated_at",
        )
        .bind(r.account_id.to_string())
        .bind(&r.client_id)
        .bind(&r.subject)
        .bind(&r.email)
        .bind(serde_json::to_string(&r.scopes)?)
        .bind(r.background_use)
        .bind(r.welcome_seen)
        .bind(ts(r.connected_at))
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: AccountId) -> Result<Option<PlanRecord>, StorageError> {
        sqlx::query("SELECT * FROM chatgpt_plan_accounts WHERE account_id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .map(|r| from_row(&r))
            .transpose()
    }

    pub async fn set_background_use(&self, id: AccountId, on: bool) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE chatgpt_plan_accounts SET background_use=?, updated_at=? WHERE account_id=?",
        )
        .bind(on)
        .bind(ts(aai_core::now()))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_welcome_seen(&self, id: AccountId) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE chatgpt_plan_accounts SET welcome_seen=1 WHERE account_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<PlanRecord, StorageError> {
    let id: String = r.get("account_id");
    Ok(PlanRecord {
        account_id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("account id {id}")))?,
        client_id: r.get("client_id"),
        subject: r.get("subject"),
        email: r.get("email"),
        scopes: serde_json::from_str(r.get("scopes"))?,
        background_use: r.get("background_use"),
        welcome_seen: r.get("welcome_seen"),
        connected_at: parse_ts(r.get("connected_at"))?,
    })
}
