//! One participant's direct conversations, summarised for a list.

use super::{CommsService, count_u64, parse_id};
use crate::error::{CommsError, CommsResult};
use crate::message::MessageKind;
use crate::participant::Participant;
use aai_core::id::{ChannelId, MessageId};
use aai_storage::parse_ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

/// Longest preview taken from a message, in characters.
pub(super) const PREVIEW_CHARS: i64 = 200;

/// The newest live message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastMessage {
    pub id: MessageId,
    pub author: Participant,
    pub kind: MessageKind,
    /// The start of the body (at most 200 characters), as written.
    pub preview: String,
    pub created_at: DateTime<Utc>,
}

/// One direct conversation, as the other party of a list sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectSummary {
    pub channel_id: ChannelId,
    pub other: Participant,
    /// `None` when nothing was ever said, or everything was deleted.
    pub last: Option<LastMessage>,
    pub unread: u64,
}

impl CommsService {
    /// Every direct conversation `me` is in, newest message first, with its
    /// last message and unread count. One query, however many there are.
    pub async fn direct_summaries(&self, me: Participant) -> CommsResult<Vec<DirectSummary>> {
        let rows = sqlx::query(
            "SELECT c.id AS channel_id, o.participant AS other,
                    l.id AS last_id, l.author AS last_author, l.kind AS last_kind,
                    substr(l.body, 1, ?2) AS preview, l.created_at AS last_at,
                    (SELECT COUNT(*) FROM comms_messages m
                      WHERE m.channel_id = c.id AND m.deleted_at IS NULL AND m.author <> ?1
                        AND m.seq > COALESCE(rs.last_read_seq, 0)) AS unread
             FROM comms_members me
             JOIN comms_channels c ON c.id = me.channel_id AND c.kind = 'direct' AND c.archived_at IS NULL
             JOIN comms_members o ON o.channel_id = c.id AND o.participant <> ?1
             LEFT JOIN comms_read_state rs ON rs.channel_id = c.id AND rs.participant = ?1
             LEFT JOIN comms_messages l ON l.seq =
                  (SELECT MAX(x.seq) FROM comms_messages x WHERE x.channel_id = c.id AND x.deleted_at IS NULL)
             WHERE me.participant = ?1
             ORDER BY l.seq DESC, c.id",
        )
        .bind(me.key())
        .bind(PREVIEW_CHARS)
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                let last = match r.get::<Option<String>, _>("last_id") {
                    None => None,
                    Some(id) => {
                        let kind: String = r.get("last_kind");
                        Some(LastMessage {
                            id: parse_id("message id", &id)?,
                            author: Participant::from_key(r.get("last_author"))?,
                            kind: MessageKind::parse(&kind).ok_or_else(|| {
                                CommsError::corrupt(format!("message kind {kind:?}"))
                            })?,
                            preview: r.get("preview"),
                            created_at: parse_ts(r.get("last_at"))?,
                        })
                    }
                };
                Ok(DirectSummary {
                    channel_id: parse_id("channel id", r.get("channel_id"))?,
                    other: Participant::from_key(r.get("other"))?,
                    last,
                    unread: count_u64(r.get("unread")),
                })
            })
            .collect()
    }

    /// The direct channel between two participants, if they ever used one.
    /// Unlike [`Self::direct_channel`] this never creates it.
    pub async fn find_direct_channel(
        &self,
        a: Participant,
        b: Participant,
    ) -> CommsResult<Option<crate::Channel>> {
        let (first, second) = if a.key() <= b.key() { (a, b) } else { (b, a) };
        self.channel_where(
            "c.direct_key = ?",
            &format!("{}|{}", first.key(), second.key()),
        )
        .await
    }
}
