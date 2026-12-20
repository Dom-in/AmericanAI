//! Read markers and unread counts.
//!
//! A participant's position in a channel is the last message they have read.
//! Unread messages are live messages after that position written by someone
//! else. Totals cover the channels the participant is an explicit member of.

use super::{CommsService, count_u64, parse_id};
use crate::error::{CommsError, CommsResult};
use crate::participant::Participant;
use aai_core::id::{ChannelId, MessageId};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadState {
    pub channel_id: ChannelId,
    pub participant: Participant,
    pub last_read_message_id: MessageId,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelUnread {
    pub channel_id: ChannelId,
    pub unread: u64,
    /// `None` when the participant has never marked anything read here.
    pub last_read_message_id: Option<MessageId>,
}

impl CommsService {
    /// Move the participant's read marker to `upto` (or to the newest message
    /// when `None`). Only [`Self::mark_unread`] moves it backwards. Returns the resulting
    /// state, or `None` if the channel has no messages to mark.
    pub async fn mark_read(
        &self,
        channel: ChannelId,
        participant: Participant,
        upto: Option<MessageId>,
    ) -> CommsResult<Option<ReadState>> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, participant).await?;
        let target: Option<(i64, String)> = match upto {
            Some(id) => {
                let row: Option<(i64, String, String)> =
                    sqlx::query_as("SELECT seq, id, channel_id FROM comms_messages WHERE id = ?")
                        .bind(id.to_string())
                        .fetch_optional(self.pool())
                        .await?;
                let (seq, id_str, message_channel) =
                    row.ok_or_else(|| CommsError::not_found("message", id))?;
                if message_channel != channel.to_string() {
                    return Err(CommsError::invalid(
                        "the message to mark read is not in this channel",
                    ));
                }
                Some((seq, id_str))
            }
            None => sqlx::query_as(
                "SELECT seq, id FROM comms_messages WHERE channel_id = ? ORDER BY seq DESC LIMIT 1",
            )
            .bind(channel.to_string())
            .fetch_optional(self.pool())
            .await?,
        };
        if let Some((seq, id)) = target {
            sqlx::query(
                "INSERT INTO comms_read_state (channel_id, participant, last_read_seq, last_read_message_id, updated_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (channel_id, participant) DO UPDATE SET
                     last_read_seq = excluded.last_read_seq,
                     last_read_message_id = excluded.last_read_message_id,
                     updated_at = excluded.updated_at
                 WHERE excluded.last_read_seq > comms_read_state.last_read_seq",
            )
            .bind(channel.to_string())
            .bind(participant.key())
            .bind(seq)
            .bind(id)
            .bind(ts(self.now()))
            .execute(self.pool())
            .await?;
        }
        self.read_state(channel, participant).await
    }

    /// Make the channel unread again for the participant from `from` on, or
    /// from the newest message somebody else wrote when `None`. The marker
    /// moves back to just before that message and never forwards. Refused
    /// when nobody else has written anything there.
    pub async fn mark_unread(
        &self,
        channel: ChannelId,
        participant: Participant,
        from: Option<MessageId>,
    ) -> CommsResult<()> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, participant).await?;
        let channel = channel.to_string();
        let (newest,): (Option<i64>,) = sqlx::query_as(
            "SELECT MAX(seq) FROM comms_messages WHERE channel_id = ? AND author <> ? AND deleted_at IS NULL",
        )
        .bind(&channel)
        .bind(participant.key())
        .fetch_one(self.pool())
        .await?;
        let start = match from {
            None => newest,
            Some(id) => {
                let row: Option<(i64,)> = sqlx::query_as(
                    "SELECT seq FROM comms_messages WHERE id = ? AND channel_id = ?",
                )
                .bind(id.to_string())
                .bind(&channel)
                .fetch_optional(self.pool())
                .await?;
                let (seq,) = row.ok_or_else(|| CommsError::not_found("message", id))?;
                newest.filter(|n| *n >= seq).map(|_| seq)
            }
        };
        let start = start.ok_or_else(|| {
            CommsError::invalid("there is no message from anyone else to mark unread")
        })?;
        let before: Option<(i64, String)> = sqlx::query_as(
            "SELECT seq, id FROM comms_messages WHERE channel_id = ? AND seq < ? ORDER BY seq DESC LIMIT 1",
        )
        .bind(&channel)
        .bind(start)
        .fetch_optional(self.pool())
        .await?;
        let query = match before {
            Some((seq, id)) => sqlx::query(
                "UPDATE comms_read_state SET last_read_seq = ?, last_read_message_id = ?, updated_at = ?
                 WHERE channel_id = ? AND participant = ? AND last_read_seq >= ?",
            )
            .bind(seq)
            .bind(id)
            .bind(ts(self.now())),
            // Nothing comes before it: as if nothing had ever been read.
            None => sqlx::query(
                "DELETE FROM comms_read_state WHERE channel_id = ? AND participant = ? AND last_read_seq >= ?",
            ),
        };
        query
            .bind(&channel)
            .bind(participant.key())
            .bind(start)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn read_state(
        &self,
        channel: ChannelId,
        participant: Participant,
    ) -> CommsResult<Option<ReadState>> {
        let row = sqlx::query("SELECT last_read_message_id, updated_at FROM comms_read_state WHERE channel_id = ? AND participant = ?")
            .bind(channel.to_string())
            .bind(participant.key())
            .fetch_optional(self.pool())
            .await?;
        row.map(|r| {
            let last: String = r.get("last_read_message_id");
            Ok(ReadState {
                channel_id: channel,
                participant,
                last_read_message_id: parse_id("message id", &last)?,
                updated_at: parse_ts(r.get("updated_at"))?,
            })
        })
        .transpose()
    }

    /// Unread messages for the participant in one channel.
    pub async fn unread_count(
        &self,
        channel: ChannelId,
        participant: Participant,
    ) -> CommsResult<u64> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, participant).await?;
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM comms_messages m
             WHERE m.channel_id = ?1 AND m.deleted_at IS NULL AND m.author <> ?2
               AND m.seq > COALESCE((SELECT last_read_seq FROM comms_read_state WHERE channel_id = ?1 AND participant = ?2), 0)",
        )
        .bind(channel.to_string())
        .bind(participant.key())
        .fetch_one(self.pool())
        .await?;
        Ok(count_u64(n))
    }

    /// Unread counts for every non-archived channel the participant is a member of.
    pub async fn unread_counts(&self, participant: Participant) -> CommsResult<Vec<ChannelUnread>> {
        let rows = sqlx::query(
            "SELECT mb.channel_id AS channel_id, COUNT(m.seq) AS unread, rs.last_read_message_id AS last_read
             FROM comms_members mb
             JOIN comms_channels c ON c.id = mb.channel_id AND c.archived_at IS NULL
             LEFT JOIN comms_read_state rs ON rs.channel_id = mb.channel_id AND rs.participant = mb.participant
             LEFT JOIN comms_messages m ON m.channel_id = mb.channel_id AND m.deleted_at IS NULL
                  AND m.author <> mb.participant AND m.seq > COALESCE(rs.last_read_seq, 0)
             WHERE mb.participant = ?
             GROUP BY mb.channel_id, rs.last_read_message_id
             ORDER BY c.created_at, c.id",
        )
        .bind(participant.key())
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                let channel: String = r.get("channel_id");
                let last: Option<String> = r.get("last_read");
                Ok(ChannelUnread {
                    channel_id: parse_id("channel id", &channel)?,
                    unread: count_u64(r.get("unread")),
                    last_read_message_id: last
                        .as_deref()
                        .map(|l| parse_id("message id", l))
                        .transpose()?,
                })
            })
            .collect()
    }

    /// Sum of [`Self::unread_counts`].
    pub async fn total_unread(&self, participant: Participant) -> CommsResult<u64> {
        Ok(self
            .unread_counts(participant)
            .await?
            .iter()
            .map(|c| c.unread)
            .sum())
    }
}
