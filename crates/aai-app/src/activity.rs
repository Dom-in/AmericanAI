//! Paged, filterable reads of the durable event log.

use crate::AppCore;
use aai_core::id::EventId;
use aai_core::{CoreResult, Event, EventKind};
use aai_storage::sqlx::{self, Row};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Position in the log: events strictly older than this one are returned.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActivityCursor {
    pub at: DateTime<Utc>,
    pub id: EventId,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ActivityQuery {
    /// Page size, 1 to 200. Defaults to 50.
    pub limit: Option<i64>,
    pub before: Option<ActivityCursor>,
    /// Empty means every kind.
    #[serde(default)]
    pub kinds: Vec<EventKind>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityPage {
    /// Newest first.
    pub events: Vec<Event>,
    /// Present when older events exist; pass it back as `before`.
    pub next: Option<ActivityCursor>,
}

impl AppCore {
    pub async fn activity(&self, q: ActivityQuery) -> CoreResult<ActivityPage> {
        let limit = q.limit.unwrap_or(50).clamp(1, 200);
        let kinds = q
            .kinds
            .iter()
            .map(kind_str)
            .collect::<Result<Vec<_>, _>>()?;
        let mut sql = String::from(
            "SELECT id, kind, at, summary, payload FROM events WHERE (?1 IS NULL OR at < ?1 OR (at = ?1 AND id < ?2))",
        );
        if !kinds.is_empty() {
            let marks = (0..kinds.len())
                .map(|i| format!("?{}", i + 3))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND kind IN ({marks})"));
        }
        sql.push_str(&format!(" ORDER BY at DESC, id DESC LIMIT {}", limit + 1));

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(q.before.map(|c| ts(c.at)))
            .bind(q.before.map(|c| c.id.to_string()));
        for k in &kinds {
            query = query.bind(k);
        }
        let rows = query
            .fetch_all(self.db.pool())
            .await
            .map_err(StorageError::from)?;
        let mut events = rows
            .iter()
            .map(event_from)
            .collect::<Result<Vec<_>, StorageError>>()?;
        let has_more = events.len() as i64 > limit;
        events.truncate(limit as usize);
        let next = if has_more {
            events.last().map(|e| ActivityCursor { at: e.at, id: e.id })
        } else {
            None
        };
        Ok(ActivityPage { events, next })
    }
}

fn kind_str(k: &EventKind) -> Result<String, StorageError> {
    Ok(serde_json::to_value(k)?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn event_from(r: &sqlx::sqlite::SqliteRow) -> Result<Event, StorageError> {
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    Ok(Event {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("event id {id}")))?,
        kind: serde_json::from_value(serde_json::Value::String(kind))?,
        at: parse_ts(r.get("at"))?,
        summary: r.get("summary"),
        payload: serde_json::from_str(r.get("payload"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seeded() -> AppCore {
        let core = AppCore::open_in_memory().await.unwrap();
        let log = core.db.events();
        for i in 0..7 {
            let kind = if i % 2 == 0 {
                EventKind::AccountConnected
            } else {
                EventKind::ModelsDiscovered
            };
            log.append(&Event::new(
                kind,
                format!("event {i}"),
                serde_json::Value::Null,
            ))
            .await
            .unwrap();
        }
        core
    }

    #[tokio::test]
    async fn pages_walk_the_whole_log_newest_first_without_gaps_or_repeats() {
        let core = seeded().await;
        let mut seen = vec![];
        let mut before = None;
        loop {
            let page = core
                .activity(ActivityQuery {
                    limit: Some(3),
                    before,
                    kinds: vec![],
                })
                .await
                .unwrap();
            seen.extend(page.events.iter().map(|e| e.summary.clone()));
            match page.next {
                Some(c) => before = Some(c),
                None => break,
            }
        }
        assert_eq!(
            seen,
            (0..7)
                .rev()
                .map(|i| format!("event {i}"))
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn kind_filter_applies_before_paging() {
        let core = seeded().await;
        let page = core
            .activity(ActivityQuery {
                limit: Some(2),
                before: None,
                kinds: vec![EventKind::ModelsDiscovered],
            })
            .await
            .unwrap();
        assert_eq!(
            page.events
                .iter()
                .map(|e| e.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["event 5", "event 3"]
        );
        let rest = core
            .activity(ActivityQuery {
                limit: Some(2),
                before: page.next,
                kinds: vec![EventKind::ModelsDiscovered],
            })
            .await
            .unwrap();
        assert_eq!(rest.events.len(), 1);
        assert!(rest.next.is_none());
    }
}
