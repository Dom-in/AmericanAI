//! Posting, editing, deleting and reading messages, including the chatter guard.

use super::inbox::{DroppedMention, InboxReason, NewInboxEntry, PostOutcome};
use super::{CommsEvent, CommsService, parse_id, parse_opt_ts};
use crate::channel::{Channel, ChannelKind};
use crate::error::{CommsError, CommsResult};
use crate::guard::GuardConfig;
use crate::message::{
    Message, MessageKind, MessagePage, MessagePayload, NewMessage, Page, References,
};
use crate::participant::Participant;
use aai_core::id::{ChannelId, MessageId};
use aai_storage::{parse_ts, ts};
use chrono::Duration;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

mod post;

/// Shared SELECT for every query that materialises a [`Message`].
pub(crate) const MESSAGE_SELECT: &str = "SELECT m.seq, m.id, m.channel_id, m.author, m.kind, m.body, m.payload, m.thread_root, m.refs, \
     m.attachments, m.created_at, m.edited_at, \
     (SELECT COUNT(*) FROM comms_messages r WHERE r.thread_root = m.id AND r.deleted_at IS NULL) AS reply_count \
     FROM comms_messages m";

/// A message after validation, ready to be written.
struct Prepared {
    id: MessageId,
    channel: Channel,
    author: Participant,
    kind: MessageKind,
    body: String,
    payload_json: String,
    thread_root: Option<MessageId>,
    refs_json: String,
    attachments_json: String,
    inbox: Vec<(Participant, InboxReason)>,
    /// Mentioned employees who join the channel with this message.
    joiners: Vec<Participant>,
    dropped: Vec<DroppedMention>,
}

impl CommsService {
    /// Post a message.
    ///
    /// Rejects with [`CommsError::NotAMember`] / [`CommsError::PermissionDenied`]
    /// when the author may not post in the channel, [`CommsError::ChannelArchived`]
    /// for archived channels, and [`CommsError::RateLimited`] /
    /// [`CommsError::DuplicateMessage`] when the chatter guard trips.
    ///
    /// Side effects: inbox entries for mentioned employees, for the addressee
    /// of structured requests, and for the other party of a direct channel.
    /// A mentioned employee who may read the channel but is not a member
    /// joins it; a mention of someone who may not read it is dropped, never
    /// fails the post (see [`Self::post_with_outcome`] to learn which).
    pub async fn post(&self, new: NewMessage) -> CommsResult<Message> {
        Ok(self.post_with_outcome(new).await?.message)
    }

    /// [`Self::post`], also reporting the mentions that were dropped because
    /// the mentioned employee may not read the channel (another company, an
    /// unknown company, or a direct conversation they are not part of).
    pub async fn post_with_outcome(&self, new: NewMessage) -> CommsResult<PostOutcome> {
        let prepared = self.prepare(new).await?;
        let id = prepared.id;
        let dropped_mentions = prepared.dropped.clone();
        let entries = {
            let _guard = self.lock().await;
            self.check_guard(&prepared).await?;
            self.write_message(&prepared).await?
        };
        let message = self.load_message(id).await?;
        self.emit(CommsEvent::MessagePosted(message.clone()));
        for entry in entries {
            self.emit(CommsEvent::InboxItemAdded(entry.into_item(&message)));
        }
        Ok(PostOutcome {
            message,
            dropped_mentions,
        })
    }

    /// Change the body of a message. Only its author may edit; the structured
    /// payload is immutable (post a new message to supersede it).
    pub async fn edit_message(
        &self,
        id: MessageId,
        editor: Participant,
        body: &str,
    ) -> CommsResult<Message> {
        let message = self.load_message(id).await?;
        if message.author != editor {
            return Err(CommsError::PermissionDenied(
                "only the author may edit a message".into(),
            ));
        }
        let channel = self.channel(message.channel_id).await?;
        if channel.is_archived() {
            return Err(CommsError::ChannelArchived(channel.id));
        }
        let body = self.normalise_body(body, &message.payload)?;
        sqlx::query(
            "UPDATE comms_messages SET body = ?, edited_at = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&body)
        .bind(ts(self.now()))
        .bind(id.to_string())
        .execute(self.pool())
        .await?;
        let message = self.load_message(id).await?;
        self.emit(CommsEvent::MessageEdited(message.clone()));
        Ok(message)
    }

    /// Soft-delete a message: it disappears from every read, the search index
    /// and inboxes, but the row is kept for audit. The author or the owner may
    /// delete. Replies in its thread stay readable.
    pub async fn delete_message(&self, id: MessageId, actor: Participant) -> CommsResult<()> {
        let message = self.load_message(id).await?;
        if message.author != actor && actor != Participant::Owner {
            return Err(CommsError::PermissionDenied(
                "only the author or the owner may delete a message".into(),
            ));
        }
        let mut tx = aai_storage::begin_write(self.pool()).await?;
        sqlx::query("UPDATE comms_messages SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL")
            .bind(ts(self.now()))
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM comms_inbox WHERE message_id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.emit(CommsEvent::MessageDeleted {
            channel_id: message.channel_id,
            message_id: id,
        });
        Ok(())
    }

    /// Read one message. Deleted messages are reported as not found.
    pub async fn get_message(&self, id: MessageId, reader: Participant) -> CommsResult<Message> {
        let message = self.load_message(id).await?;
        let channel = self.channel(message.channel_id).await?;
        self.ensure_can_read(&channel, reader).await?;
        Ok(message)
    }

    /// Every live message of a channel (top-level and replies) in posting order.
    pub async fn list_messages(
        &self,
        channel: ChannelId,
        reader: Participant,
        page: Page,
    ) -> CommsResult<MessagePage> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, reader).await?;
        self.page_messages("m.channel_id = ?", channel.to_string(), page)
            .await
    }

    /// Only top-level messages of a channel; each carries its `reply_count`.
    pub async fn list_top_level_messages(
        &self,
        channel: ChannelId,
        reader: Participant,
        page: Page,
    ) -> CommsResult<MessagePage> {
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, reader).await?;
        self.page_messages(
            "m.channel_id = ? AND m.thread_root IS NULL",
            channel.to_string(),
            page,
        )
        .await
    }

    /// The replies in a thread, oldest first. `root` may be any message of the
    /// thread; a deleted root still lists its replies.
    pub async fn thread(
        &self,
        root: MessageId,
        reader: Participant,
        page: Page,
    ) -> CommsResult<MessagePage> {
        let row = sqlx::query("SELECT channel_id, thread_root FROM comms_messages WHERE id = ?")
            .bind(root.to_string())
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| CommsError::not_found("message", root))?;
        let channel: ChannelId = parse_id("channel id", row.get("channel_id"))?;
        let root = match row.get::<Option<String>, _>("thread_root") {
            Some(actual) => parse_id("thread root", &actual)?,
            None => root,
        };
        let ch = self.channel(channel).await?;
        self.ensure_can_read(&ch, reader).await?;
        self.page_messages("m.thread_root = ?", root.to_string(), page)
            .await
    }

    /// Number of live replies in a message's thread.
    pub async fn reply_count(&self, root: MessageId, reader: Participant) -> CommsResult<u32> {
        Ok(self.get_message(root, reader).await?.reply_count)
    }

    /// Cursor paging shared by channel and thread listings. `scope` is a
    /// constant condition with exactly one placeholder, bound to `scope_value`.
    pub(crate) async fn page_messages(
        &self,
        scope: &'static str,
        scope_value: String,
        page: Page,
    ) -> CommsResult<MessagePage> {
        if page.before.is_some() && page.after.is_some() {
            return Err(CommsError::invalid(
                "give either a `before` or an `after` cursor, not both",
            ));
        }
        let limit = page.effective_limit();
        let cursor = match page.before.or(page.after) {
            Some(id) => Some(self.seq_of(id).await?),
            None => None,
        };
        let ascending = page.after.is_some();
        let mut sql = format!("{MESSAGE_SELECT} WHERE {scope} AND m.deleted_at IS NULL");
        if cursor.is_some() {
            sql.push_str(if ascending {
                " AND m.seq > ?"
            } else {
                " AND m.seq < ?"
            });
        }
        sql.push_str(if ascending {
            " ORDER BY m.seq ASC LIMIT ?"
        } else {
            " ORDER BY m.seq DESC LIMIT ?"
        });
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(scope_value);
        if let Some(seq) = cursor {
            q = q.bind(seq);
        }
        // One extra row tells us whether another page exists.
        let rows = q.bind(limit + 1).fetch_all(self.pool()).await?;
        let has_more = rows.len() as i64 > limit;
        let mut messages = rows
            .iter()
            .take(limit as usize)
            .map(message_from_row)
            .collect::<CommsResult<Vec<_>>>()?;
        if !ascending {
            messages.reverse();
        }
        Ok(MessagePage { messages, has_more })
    }

    /// Ordering position of a message, deleted or not (cursors must survive deletion).
    pub(crate) async fn seq_of(&self, id: MessageId) -> CommsResult<i64> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT seq FROM comms_messages WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.pool())
            .await?;
        row.map(|(seq,)| seq)
            .ok_or_else(|| CommsError::not_found("message", id))
    }

    /// Load a live message without access checks.
    pub(crate) async fn load_message(&self, id: MessageId) -> CommsResult<Message> {
        let sql = format!("{MESSAGE_SELECT} WHERE m.id = ? AND m.deleted_at IS NULL");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id.to_string())
            .fetch_optional(self.pool())
            .await?;
        row.as_ref()
            .map(message_from_row)
            .transpose()?
            .ok_or_else(|| CommsError::not_found("message", id))
    }
}

fn secs(n: u64) -> Duration {
    // Capped at ten years so the subtraction from "now" can never overflow.
    Duration::seconds(i64::try_from(n).unwrap_or(i64::MAX).min(315_360_000))
}

pub(crate) fn message_from_row(r: &SqliteRow) -> CommsResult<Message> {
    let id: String = r.get("id");
    let channel: String = r.get("channel_id");
    let kind_raw: String = r.get("kind");
    let kind = MessageKind::parse(&kind_raw)
        .ok_or_else(|| CommsError::corrupt(format!("message kind {kind_raw:?}")))?;
    let thread_root: Option<String> = r.get("thread_root");
    let references: References = serde_json::from_str(r.get("refs"))?;
    let reply_count: i64 = r.get("reply_count");
    Ok(Message {
        id: parse_id("message id", &id)?,
        seq: r.get("seq"),
        channel_id: parse_id("channel id", &channel)?,
        author: Participant::from_key(r.get("author"))?,
        kind,
        body: r.get("body"),
        payload: MessagePayload::from_parts(kind, serde_json::from_str(r.get("payload"))?)?,
        thread_root: thread_root
            .as_deref()
            .map(|t| parse_id("thread root", t))
            .transpose()?,
        references,
        attachments: serde_json::from_str(r.get("attachments"))?,
        reply_count: u32::try_from(reply_count).unwrap_or(0),
        created_at: parse_ts(r.get("created_at"))?,
        edited_at: parse_opt_ts(r.get("edited_at"))?,
    })
}
