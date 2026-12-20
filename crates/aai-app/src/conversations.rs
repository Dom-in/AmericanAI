//! Persisted chat conversations.
//!
//! A conversation is an ordered list of provider-neutral messages
//! ([`aai_gateway::ContentPart`]). Nothing here knows about a vendor wire
//! format, which is why the account/model can change between any two turns.

use crate::attachments::{AttachmentId, AttachmentStore, AttachmentTarget};
use aai_core::id::{AccountId, MessageId};
use aai_gateway::{ContentPart, InfoSource, ProviderKind, Role, StopReason};
use aai_security::UserId;
use aai_storage::sqlx::{self, Row, SqlitePool};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

pub const DEFAULT_TITLE: &str = "New conversation";
const TITLE_MAX_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConversationId(pub Uuid);

impl ConversationId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for ConversationId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ConversationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ConversationId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: ConversationId,
    pub title: String,
    pub system_prompt: Option<String>,
    /// Account and model the next turn will use. Either may point at something
    /// that no longer exists; callers must check before sending.
    pub account_id: Option<AccountId>,
    pub model_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub message_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewConversation {
    pub title: Option<String>,
    pub system_prompt: Option<String>,
    pub account_id: Option<AccountId>,
    pub model_id: Option<String>,
}

/// Which account and model produced an assistant message, and what it measurably cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplyMeta {
    pub account_id: AccountId,
    /// Captured at reply time so history stays readable after an account is renamed or removed.
    pub account_name: String,
    pub provider: ProviderKind,
    pub model_id: String,
    /// As reported by the provider; `None` when it reported nothing.
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    /// `None` when pricing or token counts are unknown. Never estimated.
    pub cost_usd: Option<f64>,
    pub pricing_source: Option<InfoSource>,
    pub latency_ms: u64,
    pub stop_reason: Option<StopReason>,
    /// Generation was stopped before the provider finished; content is partial and usage is unreported.
    pub cancelled: bool,
    /// Set when the router answered with a different account or model than the
    /// one chosen for the conversation: the choice that could not serve, as "account / model".
    #[serde(default)]
    pub fallback_from: Option<String>,
}

/// A classified failure of one turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnError {
    /// Stable identifier: `rate_limited`, `auth`, `quota_exhausted`, `network`, ...
    pub kind: String,
    /// `transient` | `account_unavailable` | `model_incompatible` | `fatal`
    pub class: String,
    pub message: String,
    pub retry_after_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationMessage {
    pub id: MessageId,
    pub conversation_id: ConversationId,
    pub seq: i64,
    pub role: Role,
    pub content: Vec<ContentPart>,
    pub created_at: DateTime<Utc>,
    pub reply: Option<ReplyMeta>,
    pub error: Option<TurnError>,
}

impl ConversationMessage {
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|p| {
                if let ContentPart::Text { text } = p {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Whether this row belongs in a request sent to a model.
    pub fn is_sendable(&self) -> bool {
        self.error.is_none()
            && self.content.iter().any(|p| match p {
                ContentPart::Text { text } => !text.trim().is_empty(),
                _ => true,
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationThread {
    pub conversation: Conversation,
    pub messages: Vec<ConversationMessage>,
}

/// Derive a list title from the first user message: first non-empty line, whitespace collapsed.
pub fn title_from(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return DEFAULT_TITLE.to_string();
    }
    if collapsed.chars().count() <= TITLE_MAX_CHARS {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(TITLE_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[derive(Clone)]
pub struct ConversationStore {
    pool: SqlitePool,
}

const CONV_SELECT: &str =
    "SELECT c.id, c.title, c.system_prompt, c.account_id, c.model_id, c.created_at, c.updated_at,
    (SELECT COUNT(*) FROM conversation_messages m WHERE m.conversation_id = c.id) AS message_count
    FROM conversations c";

impl ConversationStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, new: NewConversation) -> Result<Conversation, StorageError> {
        let now = aai_core::now();
        let c = Conversation {
            id: ConversationId::new(),
            title: new
                .title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| DEFAULT_TITLE.to_string()),
            system_prompt: new.system_prompt.filter(|s| !s.trim().is_empty()),
            account_id: new.account_id,
            model_id: new.model_id.filter(|m| !m.trim().is_empty()),
            created_at: now,
            updated_at: now,
            message_count: 0,
        };
        sqlx::query("INSERT INTO conversations (id, title, system_prompt, account_id, model_id, created_at, updated_at) VALUES (?,?,?,?,?,?,?)")
            .bind(c.id.to_string())
            .bind(&c.title)
            .bind(&c.system_prompt)
            .bind(c.account_id.map(|a| a.to_string()))
            .bind(&c.model_id)
            .bind(ts(c.created_at))
            .bind(ts(c.updated_at))
            .execute(&self.pool)
            .await?;
        Ok(c)
    }

    pub async fn get(&self, id: ConversationId) -> Result<Option<Conversation>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{CONV_SELECT} WHERE c.id = ?")))
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(conversation_from).transpose()
    }

    /// Most recently active first.
    pub async fn list(&self) -> Result<Vec<Conversation>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{CONV_SELECT} ORDER BY c.updated_at DESC, c.id DESC"
        )))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(conversation_from).collect()
    }

    pub async fn rename(&self, id: ConversationId, title: &str) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE conversations SET title = ? WHERE id = ?")
            .bind(title)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_system_prompt(
        &self,
        id: ConversationId,
        prompt: Option<&str>,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE conversations SET system_prompt = ? WHERE id = ?")
            .bind(prompt)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Record which account/model the next turn should use.
    pub async fn set_model(
        &self,
        id: ConversationId,
        account: AccountId,
        model_id: &str,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE conversations SET account_id = ?, model_id = ? WHERE id = ?")
            .bind(account.to_string())
            .bind(model_id)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete(&self, id: ConversationId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM conversations WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn messages(
        &self,
        id: ConversationId,
    ) -> Result<Vec<ConversationMessage>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, conversation_id, seq, role, content, reply, error, created_at FROM conversation_messages
             WHERE conversation_id = ? ORDER BY seq",
        )
        .bind(id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(message_from).collect()
    }

    /// Append a message and bump the conversation's activity time.
    pub async fn append(
        &self,
        id: ConversationId,
        role: Role,
        content: Vec<ContentPart>,
        reply: Option<ReplyMeta>,
        error: Option<TurnError>,
    ) -> Result<ConversationMessage, StorageError> {
        self.append_in(id, role, content, reply, error, None).await
    }

    /// Append a user message together with the files `by` picked for it:
    /// both are stored or neither is.
    pub(crate) async fn append_with_files(
        &self,
        id: ConversationId,
        content: Vec<ContentPart>,
        files: &[AttachmentId],
        by: UserId,
    ) -> Result<ConversationMessage, StorageError> {
        self.append_in(id, Role::User, content, None, None, Some((files, by)))
            .await
    }

    async fn append_in(
        &self,
        id: ConversationId,
        role: Role,
        content: Vec<ContentPart>,
        reply: Option<ReplyMeta>,
        error: Option<TurnError>,
        files: Option<(&[AttachmentId], UserId)>,
    ) -> Result<ConversationMessage, StorageError> {
        let now = aai_core::now();
        // IMMEDIATE: this transaction reads then writes. A deferred one fails at once with
        // "database is locked" when another connection writes in between (the busy timeout
        // does not apply to a lock upgrade), which a busy event log makes likely.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (seq,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM conversation_messages WHERE conversation_id = ?",
        )
        .bind(id.to_string())
        .fetch_one(&mut *tx)
        .await?;
        let msg = ConversationMessage {
            id: MessageId::new(),
            conversation_id: id,
            seq,
            role,
            content,
            created_at: now,
            reply,
            error,
        };
        sqlx::query("INSERT INTO conversation_messages (id, conversation_id, seq, role, content, reply, error, created_at) VALUES (?,?,?,?,?,?,?,?)")
            .bind(msg.id.to_string())
            .bind(id.to_string())
            .bind(seq)
            .bind(enum_str(&msg.role)?)
            .bind(serde_json::to_string(&msg.content)?)
            .bind(msg.reply.as_ref().map(serde_json::to_string).transpose()?)
            .bind(msg.error.as_ref().map(serde_json::to_string).transpose()?)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        if let Some((files, by)) = files {
            let target = AttachmentTarget::ConversationMessage(msg.id);
            AttachmentStore::link(&mut tx, files, &target, by).await?;
        }
        sqlx::query("UPDATE conversations SET updated_at = ? WHERE id = ?")
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(msg)
    }

    /// Remove every message after the last user message (failed, stopped or
    /// unwanted replies), so that turn can be generated again. Returns how many were removed.
    pub async fn trim_trailing_replies(&self, id: ConversationId) -> Result<u64, StorageError> {
        let r = sqlx::query(
            "DELETE FROM conversation_messages WHERE conversation_id = ?1 AND seq >
             COALESCE((SELECT MAX(seq) FROM conversation_messages WHERE conversation_id = ?1 AND role = 'user'), 0)",
        )
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected())
    }
}

fn enum_str<T: Serialize>(v: &T) -> Result<String, StorageError> {
    Ok(serde_json::to_value(v)?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn conversation_from(r: &sqlx::sqlite::SqliteRow) -> Result<Conversation, StorageError> {
    let id: String = r.get("id");
    let account: Option<String> = r.get("account_id");
    Ok(Conversation {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("conversation id {id}")))?,
        title: r.get("title"),
        system_prompt: r.get("system_prompt"),
        account_id: account
            .map(|a| {
                a.parse()
                    .map_err(|_| StorageError::Corrupt(format!("account id {a}")))
            })
            .transpose()?,
        model_id: r.get("model_id"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        message_count: r.get("message_count"),
    })
}

fn message_from(r: &sqlx::sqlite::SqliteRow) -> Result<ConversationMessage, StorageError> {
    let id: String = r.get("id");
    let conv: String = r.get("conversation_id");
    let role: String = r.get("role");
    let reply: Option<String> = r.get("reply");
    let error: Option<String> = r.get("error");
    Ok(ConversationMessage {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("message id {id}")))?,
        conversation_id: conv
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("conversation id {conv}")))?,
        seq: r.get("seq"),
        role: serde_json::from_value(serde_json::Value::String(role))?,
        content: serde_json::from_str(r.get("content"))?,
        created_at: parse_ts(r.get("created_at"))?,
        reply: reply.map(|s| serde_json::from_str(&s)).transpose()?,
        error: error.map(|s| serde_json::from_str(&s)).transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_storage::Db;

    fn text(s: &str) -> Vec<ContentPart> {
        vec![ContentPart::Text { text: s.into() }]
    }

    #[tokio::test]
    async fn messages_keep_order_and_cascade_on_delete() {
        let db = Db::open_in_memory().await.unwrap();
        let store = ConversationStore::new(db.pool().clone());
        let c = store.create(NewConversation::default()).await.unwrap();
        assert_eq!(c.title, DEFAULT_TITLE);
        store
            .append(c.id, Role::User, text("one"), None, None)
            .await
            .unwrap();
        store
            .append(c.id, Role::Assistant, text("two"), None, None)
            .await
            .unwrap();
        let msgs = store.messages(c.id).await.unwrap();
        assert_eq!(
            msgs.iter().map(|m| (m.seq, m.text())).collect::<Vec<_>>(),
            vec![(1, "one".to_string()), (2, "two".to_string())]
        );
        assert_eq!(store.get(c.id).await.unwrap().unwrap().message_count, 2);
        assert!(store.delete(c.id).await.unwrap());
        assert!(store.messages(c.id).await.unwrap().is_empty());
    }

    /// On a file database the pool has several connections. Appends race each other and the
    /// event log; every one must still land, in a gap-free order.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_appends_all_land_with_distinct_sequence_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).await.unwrap();
        let store = ConversationStore::new(db.pool().clone());
        let c = store.create(NewConversation::default()).await.unwrap();
        let tasks: Vec<_> = (0..24)
            .map(|i| {
                let store = store.clone();
                tokio::spawn(async move {
                    store
                        .append(c.id, Role::User, text(&format!("m{i}")), None, None)
                        .await
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap().unwrap();
        }
        let seqs: Vec<i64> = store
            .messages(c.id)
            .await
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect();
        assert_eq!(seqs, (1..=24).collect::<Vec<i64>>());
    }

    #[tokio::test]
    async fn trimming_removes_only_what_follows_the_last_user_message() {
        let db = Db::open_in_memory().await.unwrap();
        let store = ConversationStore::new(db.pool().clone());
        let c = store.create(NewConversation::default()).await.unwrap();
        store
            .append(c.id, Role::User, text("q1"), None, None)
            .await
            .unwrap();
        store
            .append(c.id, Role::Assistant, text("a1"), None, None)
            .await
            .unwrap();
        store
            .append(c.id, Role::User, text("q2"), None, None)
            .await
            .unwrap();
        let failed = TurnError {
            kind: "auth".into(),
            class: "account_unavailable".into(),
            message: "bad key".into(),
            retry_after_secs: None,
        };
        store
            .append(c.id, Role::Assistant, vec![], None, Some(failed))
            .await
            .unwrap();
        assert_eq!(store.trim_trailing_replies(c.id).await.unwrap(), 1);
        let msgs = store.messages(c.id).await.unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs.last().unwrap().text(), "q2");
    }

    #[test]
    fn titles_are_single_line_and_bounded() {
        assert_eq!(
            title_from("  \n  Plan the   launch\nsecond line"),
            "Plan the launch"
        );
        assert_eq!(title_from("   "), DEFAULT_TITLE);
        let long = "é".repeat(200);
        let t = title_from(&long);
        assert_eq!(t.chars().count(), TITLE_MAX_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn failed_and_empty_rows_are_not_sendable() {
        let base = ConversationMessage {
            id: MessageId::new(),
            conversation_id: ConversationId::new(),
            seq: 1,
            role: Role::Assistant,
            content: text("hello"),
            created_at: aai_core::now(),
            reply: None,
            error: None,
        };
        assert!(base.is_sendable());
        assert!(
            !ConversationMessage {
                content: vec![],
                ..base.clone()
            }
            .is_sendable()
        );
        let err = TurnError {
            kind: "network".into(),
            class: "transient".into(),
            message: "x".into(),
            retry_after_secs: None,
        };
        assert!(
            !ConversationMessage {
                error: Some(err),
                ..base
            }
            .is_sendable()
        );
    }
}
