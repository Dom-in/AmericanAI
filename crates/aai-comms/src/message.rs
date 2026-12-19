//! Message model: plain chat plus the structured work messages employees
//! exchange. Every structured kind has a typed payload so other agents (and
//! the UI) can act on a message without parsing prose.

use crate::error::CommsError;
use crate::participant::Participant;
use aai_core::id::{ChannelId, EmployeeId, MessageId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

mod payload;

pub use payload::*;

/// Discriminant of [`MessagePayload`]; what is stored in the `kind` column and
/// used for filtering.
///
/// Soft-deleted messages are never materialised: they vanish from every read
/// while their row is retained for audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Chat,
    TaskAssignment,
    ProgressUpdate,
    ResearchFinding,
    ImplementationNote,
    Question,
    Blocker,
    ReviewRequest,
    ReviewResult,
    ApprovalRequest,
    ApprovalDecision,
    CompletionReport,
    Escalation,
    HandoverNotice,
    Announcement,
    SystemNotice,
}

impl MessageKind {
    pub const ALL: [MessageKind; 16] = [
        Self::Chat,
        Self::TaskAssignment,
        Self::ProgressUpdate,
        Self::ResearchFinding,
        Self::ImplementationNote,
        Self::Question,
        Self::Blocker,
        Self::ReviewRequest,
        Self::ReviewResult,
        Self::ApprovalRequest,
        Self::ApprovalDecision,
        Self::CompletionReport,
        Self::Escalation,
        Self::HandoverNotice,
        Self::Announcement,
        Self::SystemNotice,
    ];

    /// Stable snake_case name, identical to the serde representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::TaskAssignment => "task_assignment",
            Self::ProgressUpdate => "progress_update",
            Self::ResearchFinding => "research_finding",
            Self::ImplementationNote => "implementation_note",
            Self::Question => "question",
            Self::Blocker => "blocker",
            Self::ReviewRequest => "review_request",
            Self::ReviewResult => "review_result",
            Self::ApprovalRequest => "approval_request",
            Self::ApprovalDecision => "approval_decision",
            Self::CompletionReport => "completion_report",
            Self::Escalation => "escalation",
            Self::HandoverNotice => "handover_notice",
            Self::Announcement => "announcement",
            Self::SystemNotice => "system_notice",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// First eight characters of an id: enough to tell employees apart in a digest.
pub(crate) fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Things a message points at. Mentions are supplied as ids by the author
/// (agents know who they address); names are never parsed out of free text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct References {
    #[serde(default)]
    pub tasks: Vec<TaskId>,
    #[serde(default)]
    pub mentions: Vec<EmployeeId>,
    #[serde(default)]
    pub messages: Vec<MessageId>,
}

impl References {
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.mentions.is_empty() && self.messages.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    File,
    CodeSnippet,
    Screenshot,
    Image,
    Link,
}

/// A pointer to content stored elsewhere (workspace file, artifact store,
/// URL). The bytes never live in the message table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub name: String,
    /// IANA media type, e.g. `text/x-rust` or `image/png`.
    pub media_type: String,
    /// Where the content lives: a path, artifact reference or URL.
    pub location: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    /// Position in the global message order. Strictly increasing with posting
    /// order; use it to sort, never to address a message.
    pub seq: i64,
    pub channel_id: ChannelId,
    pub author: Participant,
    pub kind: MessageKind,
    /// Markdown text.
    pub body: String,
    pub payload: MessagePayload,
    /// The top-level message this one replies to.
    pub thread_root: Option<MessageId>,
    pub references: References,
    pub attachments: Vec<Attachment>,
    /// Live replies in this message's thread (0 for replies themselves).
    pub reply_count: u32,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
}

/// Input for [`crate::CommsService::post`].
#[derive(Debug, Clone)]
pub struct NewMessage {
    pub channel_id: ChannelId,
    pub author: Participant,
    pub body: String,
    pub payload: MessagePayload,
    /// Reply inside this message's thread. Replying to a reply attaches to the same root.
    pub reply_to: Option<MessageId>,
    pub references: References,
    pub attachments: Vec<Attachment>,
}

impl NewMessage {
    /// A plain chat message.
    pub fn chat(channel_id: ChannelId, author: Participant, body: impl Into<String>) -> Self {
        Self::structured(channel_id, author, body, MessagePayload::Chat)
    }

    /// A structured work message; `body` is the human-readable rendering.
    pub fn structured(
        channel_id: ChannelId,
        author: Participant,
        body: impl Into<String>,
        payload: MessagePayload,
    ) -> Self {
        Self {
            channel_id,
            author,
            body: body.into(),
            payload,
            reply_to: None,
            references: References::default(),
            attachments: Vec::new(),
        }
    }

    pub fn reply_to(mut self, message: MessageId) -> Self {
        self.reply_to = Some(message);
        self
    }

    pub fn mention(mut self, employee: EmployeeId) -> Self {
        self.references.mentions.push(employee);
        self
    }

    pub fn reference_task(mut self, task: TaskId) -> Self {
        self.references.tasks.push(task);
        self
    }

    pub fn reference_message(mut self, message: MessageId) -> Self {
        self.references.messages.push(message);
        self
    }

    pub fn attach(mut self, attachment: Attachment) -> Self {
        self.attachments.push(attachment);
        self
    }
}

/// Paging over a channel or thread. Results are always returned oldest first.
///
/// * neither cursor: the most recent `limit` messages;
/// * `before`: the `limit` messages immediately older than the cursor;
/// * `after`: the `limit` messages immediately newer than the cursor.
///
/// Supplying both cursors is rejected.
#[derive(Debug, Clone, Copy, Default)]
pub struct Page {
    pub before: Option<MessageId>,
    pub after: Option<MessageId>,
    /// Clamped to 1..=500; `0` means the default of 50.
    pub limit: u32,
}

impl Page {
    pub fn latest(limit: u32) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    pub fn before(message: MessageId, limit: u32) -> Self {
        Self {
            before: Some(message),
            after: None,
            limit,
        }
    }

    pub fn after(message: MessageId, limit: u32) -> Self {
        Self {
            before: None,
            after: Some(message),
            limit,
        }
    }

    pub(crate) fn effective_limit(&self) -> i64 {
        if self.limit == 0 {
            50
        } else {
            i64::from(self.limit.min(500))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePage {
    /// Oldest first.
    pub messages: Vec<Message>,
    /// More messages exist beyond this page in the direction of travel.
    pub has_more: bool,
}

#[cfg(test)]
mod tests;
