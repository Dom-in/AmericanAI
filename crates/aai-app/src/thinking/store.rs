//! Saved thinking levels and the record of what models were sent
//! (migration `0106_thinking_levels.sql`).

use super::ThinkingScope;
use aai_core::id::EmployeeId;
use aai_gateway::{Effort, EffortUse};
use aai_storage::sqlx::{self, Row, SqlitePool};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// A model call that did not get the level asked for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThinkingChange {
    pub at: DateTime<Utc>,
    pub model_id: String,
    #[serde(flatten)]
    pub effort: EffortUse,
}

#[derive(Clone)]
pub(crate) struct ThinkingStore {
    pool: SqlitePool,
}

fn level(s: &str) -> Result<Effort, StorageError> {
    Effort::parse(s).ok_or_else(|| StorageError::Corrupt(format!("thinking level {s}")))
}

impl ThinkingStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn get(&self, scope: ThinkingScope) -> Result<Option<Effort>, StorageError> {
        let (kind, id) = scope.parts();
        sqlx::query_scalar::<_, String>(
            "SELECT level FROM thinking_levels WHERE scope = ? AND scope_id = ?",
        )
        .bind(kind)
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|s| level(&s))
        .transpose()
    }

    /// `None` removes the choice, so the provider's default applies again.
    pub(crate) async fn set(
        &self,
        scope: ThinkingScope,
        choice: Option<Effort>,
        by: &str,
    ) -> Result<(), StorageError> {
        let (kind, id) = scope.parts();
        let Some(choice) = choice else {
            sqlx::query("DELETE FROM thinking_levels WHERE scope = ? AND scope_id = ?")
                .bind(kind)
                .bind(id)
                .execute(&self.pool)
                .await?;
            return Ok(());
        };
        sqlx::query(
            "INSERT INTO thinking_levels (scope, scope_id, level, updated_by, updated_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(scope, scope_id) DO UPDATE SET level = excluded.level,
               updated_by = excluded.updated_by, updated_at = excluded.updated_at",
        )
        .bind(kind)
        .bind(id)
        .bind(choice.as_str())
        .bind(by)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The employee's newest call, when it got another level than `asked`.
    pub(crate) async fn last_change(
        &self,
        employee: EmployeeId,
        asked: Effort,
    ) -> Result<Option<ThinkingChange>, StorageError> {
        let row = sqlx::query(
            "SELECT at, model_id, asked, used FROM model_call_effort
             WHERE employee_id = ? ORDER BY at DESC, id DESC LIMIT 1",
        )
        .bind(employee.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = row else { return Ok(None) };
        let effort = EffortUse {
            asked: level(r.get("asked"))?,
            used: r
                .get::<Option<String>, _>("used")
                .map(|s| level(&s))
                .transpose()?,
        };
        Ok(
            (effort.asked == asked && effort.changed()).then_some(ThinkingChange {
                at: parse_ts(r.get("at"))?,
                model_id: r.get("model_id"),
                effort,
            }),
        )
    }
}
