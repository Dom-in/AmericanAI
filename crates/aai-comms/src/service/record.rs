//! The record of conversations: what a signed-in person may look back on in
//! the companies they run.
//!
//! This is not a participant's view. A person who runs a company reads every
//! channel, announcement and task discussion of it, and what its employees
//! wrote to each other in private, without being a member. A conversation
//! between an employee and a *person* stays with that person: it is in the
//! record of that person only.
//!
//! The companies are the caller's decision (role and company scope); this
//! module keeps every read inside them. It does so in the SQL, so that no
//! count, page or search result can hint at a conversation outside. The
//! company of a direct conversation is that of its employees, who must all
//! belong to the given companies. An employee or task that is gone or of no
//! known company is left out: the boundary fails closed.

use super::channels::{COLS, channel_from_row};
use super::directs::{LastMessage, PREVIEW_CHARS};
use super::messages::{MESSAGE_SELECT, message_from_row};
use super::search::{SearchBackend, fts_match_expression, like_pattern, search_terms};
use super::{CommsService, count_u64, parse_id};
use crate::channel::Channel;
use crate::error::{CommsError, CommsResult};
use crate::message::{Message, MessageKind, MessagePage};
use crate::participant::Participant;
use aai_core::id::{ChannelId, CompanyId, MessageId};
use aai_storage::parse_ts;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

/// Who looks, and in which companies they may.
#[derive(Debug, Clone)]
pub struct RecordScope {
    pub reader: Participant,
    pub companies: Vec<CompanyId>,
}

#[derive(Debug, Clone, Default)]
pub struct RecordFilter {
    /// Only conversations this participant is in or has written in.
    pub person: Option<Participant>,
    /// Storage tags of the kinds to keep (see [`crate::ChannelKind::tag`]);
    /// empty keeps all.
    pub kinds: Vec<&'static str>,
    pub include_archived: bool,
}

/// One conversation of the record.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordEntry {
    pub channel: Channel,
    pub company: CompanyId,
    /// Explicit members, employees and people alike.
    pub members: Vec<Participant>,
    /// The title of the task a discussion belongs to.
    pub task_title: Option<String>,
    pub last: Option<LastMessage>,
    /// What the reader has not read, where they are a member.
    pub unread: u64,
}

/// Which part of a conversation to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordPage {
    Latest,
    Before(MessageId),
    After(MessageId),
    /// The page that ends with this message.
    UpTo(MessageId),
}

/// The company a conversation belongs to.
const COMPANY: &str = "(CASE c.kind
    WHEN 'direct' THEN (SELECT e.company_id FROM comms_members mb JOIN employees e ON e.id = substr(mb.participant, 10)
                        WHERE mb.channel_id = c.id AND mb.participant LIKE 'employee:%' LIMIT 1)
    WHEN 'task' THEN COALESCE(c.company_id, (SELECT t.company_id FROM tasks t WHERE t.id = c.scope_id))
    ELSE c.company_id END)";

/// ?1 the reader, ?2 the companies as a JSON list, ?3 a participant or NULL,
/// ?4 the kinds as a JSON list or NULL, ?5 whether to keep archived ones.
fn visible() -> String {
    format!(
        "{COMPANY} IN (SELECT value FROM json_each(?2))
         AND (c.kind <> 'direct' OR (
              (EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant = ?1)
               OR NOT EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant NOT LIKE 'employee:%'))
              AND NOT EXISTS (SELECT 1 FROM comms_members mb LEFT JOIN employees e ON e.id = substr(mb.participant, 10)
                              WHERE mb.channel_id = c.id AND mb.participant LIKE 'employee:%'
                                AND (e.company_id IS NULL OR e.company_id NOT IN (SELECT value FROM json_each(?2))))))
         AND (?3 IS NULL
              OR EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant = ?3)
              OR EXISTS (SELECT 1 FROM comms_messages w WHERE w.channel_id = c.id AND w.author = ?3 AND w.deleted_at IS NULL))
         AND (?4 IS NULL OR c.kind IN (SELECT value FROM json_each(?4)))
         AND (?5 OR c.archived_at IS NULL)"
    )
}

/// The values of [`visible`], in order.
struct Binds {
    reader: String,
    companies: String,
    person: Option<String>,
    kinds: Option<String>,
    archived: bool,
}

impl Binds {
    fn new(scope: &RecordScope, filter: &RecordFilter) -> CommsResult<Self> {
        let companies: Vec<String> = scope.companies.iter().map(ToString::to_string).collect();
        Ok(Self {
            reader: scope.reader.key(),
            companies: serde_json::to_string(&companies)?,
            person: filter.person.map(|p| p.key()),
            kinds: match filter.kinds.is_empty() {
                true => None,
                false => Some(serde_json::to_string(&filter.kinds)?),
            },
            archived: filter.include_archived,
        })
    }
}

impl CommsService {
    /// The conversations in scope, the one with the newest message first, at
    /// most `limit`, and whether there are more. One nobody has written in is
    /// left out, except a team channel: somebody made that on purpose.
    pub async fn record(
        &self,
        scope: &RecordScope,
        filter: &RecordFilter,
        limit: u32,
    ) -> CommsResult<(Vec<RecordEntry>, bool)> {
        let limit = limit.clamp(1, 500);
        let mut entries = self.record_where(scope, filter, None, limit + 1).await?;
        let more = entries.len() > limit as usize;
        entries.truncate(limit as usize);
        Ok((entries, more))
    }

    /// One conversation. Outside the scope it is not found, like one that
    /// does not exist.
    pub async fn record_entry(
        &self,
        scope: &RecordScope,
        channel: ChannelId,
    ) -> CommsResult<RecordEntry> {
        let all = RecordFilter {
            include_archived: true,
            ..RecordFilter::default()
        };
        self.record_where(scope, &all, Some(channel), 1)
            .await?
            .pop()
            .ok_or_else(|| CommsError::not_found("channel", channel))
    }

    async fn record_where(
        &self,
        scope: &RecordScope,
        filter: &RecordFilter,
        only: Option<ChannelId>,
        limit: u32,
    ) -> CommsResult<Vec<RecordEntry>> {
        // Assembled from constants only; every value is bound.
        let sql = format!(
            "SELECT {COLS}, {COMPANY} AS record_company,
                    (SELECT t.title FROM tasks t WHERE c.kind = 'task' AND t.id = c.scope_id) AS task_title,
                    (SELECT json_group_array(mb.participant) FROM
                       (SELECT participant FROM comms_members WHERE channel_id = c.id ORDER BY joined_at, participant) mb) AS members,
                    l.id AS last_id, l.author AS last_author, l.kind AS last_kind,
                    substr(l.body, 1, ?8) AS last_preview, l.created_at AS last_at,
                    (SELECT COUNT(*) FROM comms_messages m
                      WHERE m.channel_id = c.id AND m.deleted_at IS NULL AND m.author <> ?1
                        AND m.seq > COALESCE((SELECT rs.last_read_seq FROM comms_read_state rs WHERE rs.channel_id = c.id AND rs.participant = ?1), 0)
                        AND EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant = ?1)) AS unread
             FROM comms_channels c
             LEFT JOIN comms_messages l ON l.seq =
                  (SELECT MAX(x.seq) FROM comms_messages x WHERE x.channel_id = c.id AND x.deleted_at IS NULL)
             WHERE {} AND (?6 IS NULL OR c.id = ?6)
               AND (l.seq IS NOT NULL OR c.kind = 'team' OR ?6 IS NOT NULL)
             ORDER BY COALESCE(l.created_at, c.created_at) DESC, c.id LIMIT ?7",
            visible()
        );
        let b = Binds::new(scope, filter)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(b.reader)
            .bind(b.companies)
            .bind(b.person)
            .bind(b.kinds)
            .bind(b.archived)
            .bind(only.map(|c| c.to_string()))
            .bind(i64::from(limit))
            .bind(PREVIEW_CHARS)
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(entry_from_row).collect()
    }

    /// Part of one conversation, oldest first. `has_more` is about the
    /// direction read: older messages, or newer ones for
    /// [`RecordPage::After`]. A message of another conversation is no place
    /// to read from and counts as not found.
    pub async fn record_messages(
        &self,
        scope: &RecordScope,
        channel: ChannelId,
        page: RecordPage,
        limit: u32,
    ) -> CommsResult<MessagePage> {
        self.record_entry(scope, channel).await?;
        let at = match page {
            RecordPage::Latest => None,
            RecordPage::Before(id) | RecordPage::After(id) | RecordPage::UpTo(id) => {
                let row: Option<(i64,)> = sqlx::query_as(
                    "SELECT seq FROM comms_messages WHERE id = ? AND channel_id = ?",
                )
                .bind(id.to_string())
                .bind(channel.to_string())
                .fetch_optional(self.pool())
                .await?;
                Some(row.ok_or_else(|| CommsError::not_found("message", id))?.0)
            }
        };
        let (condition, order) = match page {
            RecordPage::Latest => ("?2 IS NULL", "DESC"),
            RecordPage::Before(_) => ("m.seq < ?2", "DESC"),
            RecordPage::UpTo(_) => ("m.seq <= ?2", "DESC"),
            RecordPage::After(_) => ("m.seq > ?2", "ASC"),
        };
        let sql = format!(
            "{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.deleted_at IS NULL AND {condition} ORDER BY m.seq {order} LIMIT ?3"
        );
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(channel.to_string())
            .bind(at)
            .bind(i64::from(limit) + 1)
            .fetch_all(self.pool())
            .await?;
        let has_more = rows.len() > limit as usize;
        let mut messages = rows
            .iter()
            .take(limit as usize)
            .map(message_from_row)
            .collect::<CommsResult<Vec<_>>>()?;
        if order == "DESC" {
            messages.reverse();
        }
        Ok(MessagePage { messages, has_more })
    }

    /// Messages in scope that contain every word of `text`, newest first.
    /// `before` continues after the last one of the page before. Text
    /// without a searchable word finds nothing.
    pub async fn record_search(
        &self,
        scope: &RecordScope,
        filter: &RecordFilter,
        text: &str,
        before: Option<MessageId>,
        limit: u32,
    ) -> CommsResult<(Vec<Message>, bool)> {
        let terms = search_terms(text);
        if terms.is_empty() {
            return Ok((Vec::new(), false));
        }
        let before = match before {
            Some(id) => Some(self.seq_of(id).await?),
            None => None,
        };
        let (matches, words) = match self.search_backend().await? {
            SearchBackend::Fts5 => (
                "m.seq IN (SELECT rowid FROM comms_messages_fts WHERE comms_messages_fts MATCH ?8)"
                    .to_string(),
                vec![fts_match_expression(&terms)],
            ),
            SearchBackend::Like => (
                (0..terms.len())
                    .map(|i| format!("m.body LIKE ?{} ESCAPE '\\'", i + 8))
                    .collect::<Vec<_>>()
                    .join(" AND "),
                terms.iter().map(|t| like_pattern(t)).collect(),
            ),
        };
        let sql = format!(
            "{MESSAGE_SELECT} WHERE m.deleted_at IS NULL AND (?6 IS NULL OR m.seq < ?6) AND {matches}
             AND EXISTS (SELECT 1 FROM comms_channels c WHERE c.id = m.channel_id AND {})
             ORDER BY m.seq DESC LIMIT ?7",
            visible()
        );
        let limit = limit.clamp(1, 200);
        let b = Binds::new(scope, filter)?;
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(b.reader)
            .bind(b.companies)
            .bind(b.person)
            .bind(b.kinds)
            .bind(b.archived)
            .bind(before)
            .bind(i64::from(limit) + 1);
        for word in words {
            q = q.bind(word);
        }
        let rows = q.fetch_all(self.pool()).await?;
        let more = rows.len() > limit as usize;
        let found = rows
            .iter()
            .take(limit as usize)
            .map(message_from_row)
            .collect::<CommsResult<Vec<_>>>()?;
        Ok((found, more))
    }

    /// How many messages of company channels and announcements wait in an
    /// employee's inbox. Direct messages and task discussions are not
    /// counted.
    pub async fn channel_news(&self, who: Participant) -> CommsResult<u64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM comms_inbox i
             JOIN comms_channels c ON c.id = i.channel_id AND c.archived_at IS NULL
             JOIN comms_messages m ON m.id = i.message_id AND m.deleted_at IS NULL
             WHERE i.recipient = ? AND i.handled_at IS NULL AND c.kind NOT IN ('direct', 'task')",
        )
        .bind(who.key())
        .fetch_one(self.pool())
        .await?;
        Ok(count_u64(n))
    }
}

fn entry_from_row(r: &SqliteRow) -> CommsResult<RecordEntry> {
    let members: Vec<String> = serde_json::from_str(r.get("members"))?;
    let last = match r.get::<Option<String>, _>("last_id") {
        None => None,
        Some(id) => {
            let kind: String = r.get("last_kind");
            Some(LastMessage {
                id: parse_id("message id", &id)?,
                author: Participant::from_key(r.get("last_author"))?,
                kind: MessageKind::parse(&kind)
                    .ok_or_else(|| CommsError::corrupt(format!("message kind {kind:?}")))?,
                preview: r.get("last_preview"),
                created_at: parse_ts(r.get("last_at"))?,
            })
        }
    };
    Ok(RecordEntry {
        channel: channel_from_row(r)?,
        company: parse_id("company id", r.get("record_company"))?,
        members: members
            .iter()
            .map(|m| Participant::from_key(m))
            .collect::<CommsResult<_>>()?,
        task_title: r.get("task_title"),
        last,
        unread: count_u64(r.get("unread")),
    })
}
