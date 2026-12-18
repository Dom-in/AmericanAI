//! Read access to the durable event log (`events` table).
//!
//! Contract relied on: `kind` holds the snake_case name of
//! `aai_core::EventKind`, `at` is RFC3339 UTC text, `payload` is JSON written
//! by the producing crate. The log is fed by a bus subscriber that can lag;
//! an event dropped there was never stored, so every count taken from this
//! table is a count of *recorded* events.

use crate::error::AnalyticsResult;
use crate::range::TimeRange;
use crate::sql::{Sql, get_string, get_ts};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::SqlitePool;

pub(crate) const EVENT_LOG_NOTE: &str = "counted from the durable event log; an event the log \
     writer dropped while lagging was never stored and cannot be counted";

#[derive(Debug, Clone)]
pub(crate) struct EventRow {
    pub kind: String,
    pub at: DateTime<Utc>,
    pub summary: String,
    pub payload: Value,
}

impl EventRow {
    /// A string field of the payload, by JSON pointer (e.g. "/from/account_id").
    pub(crate) fn text(&self, pointer: &str) -> Option<&str> {
        self.payload.pointer(pointer).and_then(Value::as_str)
    }
}

/// Bounds for an event query.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Window {
    /// `[range.start, range.end)`
    In(TimeRange),
    /// Everything before `end` (state reconstruction needs the history).
    Before(DateTime<Utc>),
    /// `[from, end)`
    Between(DateTime<Utc>, DateTime<Utc>),
}

/// Events of the given kinds, oldest first.
pub(crate) async fn fetch(
    pool: &SqlitePool,
    kinds: &[&'static str],
    window: Window,
) -> AnalyticsResult<Vec<EventRow>> {
    if kinds.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql =
        Sql::new("SELECT ev.kind, ev.at, ev.summary, ev.payload FROM events ev WHERE ev.kind IN (");
    for (i, k) in kinds.iter().enumerate() {
        sql.push(if i == 0 { "?" } else { ", ?" }).bind(*k);
    }
    sql.push(")");
    match window {
        Window::In(r) => {
            sql.push_bind("AND ev.at >= ?", r.start_text());
            sql.push_bind("AND ev.at < ?", r.end_text());
        }
        Window::Before(end) => {
            sql.push_bind("AND ev.at < ?", aai_storage::ts(end));
        }
        Window::Between(from, end) => {
            sql.push_bind("AND ev.at >= ?", aai_storage::ts(from));
            sql.push_bind("AND ev.at < ?", aai_storage::ts(end));
        }
    }
    sql.push("ORDER BY ev.at, ev.id");
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let payload: String = get_string(r, "payload")?;
            Ok(EventRow {
                kind: get_string(r, "kind")?,
                at: get_ts(r, "at", "events")?,
                summary: get_string(r, "summary")?,
                payload: serde_json::from_str(&payload)?,
            })
        })
        .collect()
}
