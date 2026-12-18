use crate::{StorageError, ts};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::SqlitePool;

/// Typed key/value settings persisted as JSON.
#[derive(Clone)]
pub struct Settings {
    pool: SqlitePool,
}

impl Settings {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|(v,)| serde_json::from_str(&v).map_err(StorageError::from))
            .transpose()
    }

    pub async fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(serde_json::to_string(value)?)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::Db;

    #[tokio::test]
    async fn settings_upsert() {
        let db = Db::open_in_memory().await.unwrap();
        let s = db.settings();
        assert_eq!(s.get::<u32>("x").await.unwrap(), None);
        s.set("x", &1u32).await.unwrap();
        s.set("x", &2u32).await.unwrap();
        assert_eq!(s.get::<u32>("x").await.unwrap(), Some(2));
    }
}
