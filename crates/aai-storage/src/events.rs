use crate::{StorageError, parse_ts, ts};
use aai_core::{Event, EventKind};
use sqlx::{Row, SqlitePool};

/// Durable, append-only activity and audit log.
#[derive(Clone)]
pub struct EventLog {
    pool: SqlitePool,
}

impl EventLog {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn append(&self, e: &Event) -> Result<(), StorageError> {
        sqlx::query("INSERT INTO events (id, kind, at, summary, payload) VALUES (?, ?, ?, ?, ?)")
            .bind(e.id.to_string())
            .bind(
                serde_json::to_value(e.kind)?
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
            .bind(ts(e.at))
            .bind(&e.summary)
            .bind(serde_json::to_string(&e.payload)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Most recent events first.
    pub async fn recent(&self, limit: i64) -> Result<Vec<Event>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, kind, at, summary, payload FROM events ORDER BY at DESC, id DESC LIMIT ?",
        )
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                let kind: String = r.get("kind");
                let id: String = r.get("id");
                Ok(Event {
                    id: id
                        .parse()
                        .map_err(|_| StorageError::Corrupt(format!("event id {id}")))?,
                    kind: serde_json::from_value::<EventKind>(serde_json::Value::String(kind))?,
                    at: parse_ts(r.get("at"))?,
                    summary: r.get("summary"),
                    payload: serde_json::from_str(r.get("payload"))?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::Db;
    use aai_core::{Event, EventKind};

    #[tokio::test]
    async fn events_roundtrip_newest_first() {
        let db = Db::open_in_memory().await.unwrap();
        let log = db.events();
        let a = Event::new(
            EventKind::CompanyCreated,
            "first",
            serde_json::json!({"a": 1}),
        );
        let b = Event::new(EventKind::EmployeeHired, "second", serde_json::Value::Null);
        log.append(&a).await.unwrap();
        log.append(&b).await.unwrap();
        let got = log.recent(10).await.unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].id, b.id);
        assert_eq!(got[1].payload["a"], 1);
    }
}
