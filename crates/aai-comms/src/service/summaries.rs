//! Producing and storing channel summaries.

use super::messages::{MESSAGE_SELECT, message_from_row};
use super::{CommsService, parse_id};
use crate::error::{CommsError, CommsResult};
use crate::participant::Participant;
use crate::summary::ChannelSummary;
use aai_core::id::ChannelId;
use aai_storage::{parse_ts, ts};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

const COLS: &str = "id, channel_id, from_seq, to_seq, from_message_id, to_message_id, message_count, generator, summary, created_at";

/// Most messages one summary covers; a longer backlog is summarised in several calls.
const MAX_SUMMARY_BATCH: i64 = 400;

impl CommsService {
    /// Summarise the messages posted since the channel's last summary.
    ///
    /// Does nothing and returns `None` while fewer than `min_messages` are
    /// waiting, so this can be called after every post or on a timer. Each
    /// summary records exactly which messages it covers; ranges never overlap.
    pub async fn summarise_channel(
        &self,
        channel: ChannelId,
        min_messages: u32,
    ) -> CommsResult<Option<ChannelSummary>> {
        let ch = self.channel(channel).await?;
        let covered = self
            .latest_summary_unchecked(channel)
            .await?
            .map_or(0, |s| s.to_seq);
        let sql = format!(
            "{MESSAGE_SELECT} WHERE m.channel_id = ? AND m.deleted_at IS NULL AND m.seq > ? ORDER BY m.seq ASC LIMIT ?"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(channel.to_string())
            .bind(covered)
            .bind(MAX_SUMMARY_BATCH)
            .fetch_all(self.pool())
            .await?;
        let messages = rows
            .iter()
            .map(message_from_row)
            .collect::<CommsResult<Vec<_>>>()?;
        let (Some(first), Some(last)) = (messages.first(), messages.last()) else {
            return Ok(None);
        };
        if messages.len() < min_messages.max(1) as usize {
            return Ok(None);
        }
        let text = self.summariser().summarise(&ch, &messages).await?;
        let text = text.trim();
        if text.is_empty() {
            return Err(CommsError::Summariser(format!(
                "summariser {:?} returned an empty summary",
                self.summariser().name()
            )));
        }
        let row = sqlx::query(
            "INSERT INTO comms_summaries (channel_id, from_seq, to_seq, from_message_id, to_message_id, message_count, generator, summary, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(channel.to_string())
        .bind(first.seq)
        .bind(last.seq)
        .bind(first.id.to_string())
        .bind(last.id.to_string())
        .bind(messages.len() as i64)
        .bind(self.summariser().name())
        .bind(text)
        .bind(ts(self.now()))
        .fetch_one(self.pool())
        .await?;
        let id: i64 = row.get("id");
        let sql = format!("SELECT {COLS} FROM comms_summaries WHERE id = ?");
        let stored = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .fetch_one(self.pool())
            .await?;
        summary_from_row(&stored).map(Some)
    }

    /// The most recent summary of a channel.
    pub async fn latest_summary(
        &self,
        channel: ChannelId,
        reader: Participant,
    ) -> CommsResult<Option<ChannelSummary>> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, reader).await?;
        self.latest_summary_unchecked(channel).await
    }

    async fn latest_summary_unchecked(
        &self,
        channel: ChannelId,
    ) -> CommsResult<Option<ChannelSummary>> {
        let sql = format!(
            "SELECT {COLS} FROM comms_summaries WHERE channel_id = ? ORDER BY to_seq DESC LIMIT 1"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(channel.to_string())
            .fetch_optional(self.pool())
            .await?;
        row.as_ref().map(summary_from_row).transpose()
    }

    /// Every summary of a channel, oldest range first.
    pub async fn list_summaries(
        &self,
        channel: ChannelId,
        reader: Participant,
    ) -> CommsResult<Vec<ChannelSummary>> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, reader).await?;
        let sql =
            format!("SELECT {COLS} FROM comms_summaries WHERE channel_id = ? ORDER BY to_seq ASC");
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(channel.to_string())
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(summary_from_row).collect()
    }
}

fn summary_from_row(r: &SqliteRow) -> CommsResult<ChannelSummary> {
    let channel: String = r.get("channel_id");
    let from: String = r.get("from_message_id");
    let to: String = r.get("to_message_id");
    let count: i64 = r.get("message_count");
    Ok(ChannelSummary {
        id: r.get("id"),
        channel_id: parse_id("channel id", &channel)?,
        from_message_id: parse_id("message id", &from)?,
        to_message_id: parse_id("message id", &to)?,
        from_seq: r.get("from_seq"),
        to_seq: r.get("to_seq"),
        message_count: u32::try_from(count).unwrap_or(0),
        generator: r.get("generator"),
        summary: r.get("summary"),
        created_at: parse_ts(r.get("created_at"))?,
    })
}
