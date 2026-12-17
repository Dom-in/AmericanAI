//! Message model: plain chat plus the structured work messages employees
//! exchange. Every structured kind has a typed payload so other agents (and
//! the UI) can act on a message without parsing prose.

use crate::error::CommsError;
use crate::participant::Participant;
use aai_core::id::{ChannelId, EmployeeId, MessageId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskAssignment {
    pub task: TaskId,
    pub assignee: EmployeeId,
    pub assigned_by: Participant,
    pub title: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub deadline: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressUpdate {
    #[serde(default)]
    pub task: Option<TaskId>,
    /// 0-100 when the author can estimate it.
    #[serde(default)]
    pub percent_complete: Option<u8>,
    pub summary: String,
    #[serde(default)]
    pub next_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchFinding {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub topic: String,
    pub finding: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub confidence: Option<Confidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImplementationNote {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub summary: String,
    /// Files or components touched.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub question: String,
    #[serde(default)]
    pub addressed_to: Option<Participant>,
    /// The author cannot continue until this is answered.
    #[serde(default)]
    pub blocking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub description: String,
    /// What would unblock the work.
    #[serde(default)]
    pub needs: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRequest {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub reviewer: Participant,
    pub summary: String,
    /// What to review: paths, branch names, document references.
    #[serde(default)]
    pub artifacts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewResult {
    #[serde(default)]
    pub task: Option<TaskId>,
    /// The review request message this answers, when known.
    #[serde(default)]
    pub request: Option<MessageId>,
    pub approved: bool,
    #[serde(default)]
    pub findings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub approver: Participant,
    /// The action that needs approval.
    pub action: String,
    #[serde(default)]
    pub justification: String,
    /// Free-form risk label supplied by the requester (e.g. `high`).
    #[serde(default)]
    pub risk: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDecision {
    #[serde(default)]
    pub task: Option<TaskId>,
    /// The approval request message this decides, when known.
    #[serde(default)]
    pub request: Option<MessageId>,
    pub approved: bool,
    pub decided_by: Participant,
    #[serde(default)]
    pub comment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionReport {
    #[serde(default)]
    pub task: Option<TaskId>,
    pub summary: String,
    #[serde(default)]
    pub deliverables: Vec<String>,
    /// Evidence that acceptance criteria are met (test output references etc.).
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escalation {
    pub from: EmployeeId,
    pub to: Participant,
    pub reason: String,
    #[serde(default)]
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverNotice {
    /// Runtime run id, kept as a string so this crate does not depend on the runtime.
    pub run_id: String,
    pub from_model: String,
    pub to_model: String,
    pub reason: String,
    #[serde(default)]
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemNotice {
    /// Machine-readable notice code (e.g. `model_switched`).
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub details: serde_json::Value,
}

/// The typed content of a message. Serialises as `{"kind": "...", "data": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum MessagePayload {
    Chat,
    TaskAssignment(TaskAssignment),
    ProgressUpdate(ProgressUpdate),
    ResearchFinding(ResearchFinding),
    ImplementationNote(ImplementationNote),
    Question(Question),
    Blocker(Blocker),
    ReviewRequest(ReviewRequest),
    ReviewResult(ReviewResult),
    ApprovalRequest(ApprovalRequest),
    ApprovalDecision(ApprovalDecision),
    CompletionReport(CompletionReport),
    Escalation(Escalation),
    HandoverNotice(HandoverNotice),
    Announcement(Announcement),
    SystemNotice(SystemNotice),
}

impl MessagePayload {
    pub fn kind(&self) -> MessageKind {
        match self {
            Self::Chat => MessageKind::Chat,
            Self::TaskAssignment(_) => MessageKind::TaskAssignment,
            Self::ProgressUpdate(_) => MessageKind::ProgressUpdate,
            Self::ResearchFinding(_) => MessageKind::ResearchFinding,
            Self::ImplementationNote(_) => MessageKind::ImplementationNote,
            Self::Question(_) => MessageKind::Question,
            Self::Blocker(_) => MessageKind::Blocker,
            Self::ReviewRequest(_) => MessageKind::ReviewRequest,
            Self::ReviewResult(_) => MessageKind::ReviewResult,
            Self::ApprovalRequest(_) => MessageKind::ApprovalRequest,
            Self::ApprovalDecision(_) => MessageKind::ApprovalDecision,
            Self::CompletionReport(_) => MessageKind::CompletionReport,
            Self::Escalation(_) => MessageKind::Escalation,
            Self::HandoverNotice(_) => MessageKind::HandoverNotice,
            Self::Announcement(_) => MessageKind::Announcement,
            Self::SystemNotice(_) => MessageKind::SystemNotice,
        }
    }

    /// The JSON stored in the `payload` column: the inner struct, or `null` for chat.
    pub fn data(&self) -> Result<serde_json::Value, CommsError> {
        let mut tagged = serde_json::to_value(self)?;
        Ok(tagged
            .get_mut("data")
            .map(serde_json::Value::take)
            .unwrap_or(serde_json::Value::Null))
    }

    /// Rebuild a payload from the stored kind and data. Fails if the data does
    /// not match the kind's schema, so a corrupt row is reported, not guessed at.
    pub fn from_parts(kind: MessageKind, data: serde_json::Value) -> Result<Self, CommsError> {
        let mut tagged = serde_json::Map::new();
        tagged.insert(
            "kind".into(),
            serde_json::Value::String(kind.as_str().into()),
        );
        if !data.is_null() {
            tagged.insert("data".into(), data);
        }
        Ok(serde_json::from_value(serde_json::Value::Object(tagged))?)
    }

    /// The task this message is explicitly about, if its payload names one.
    pub fn task(&self) -> Option<TaskId> {
        match self {
            Self::TaskAssignment(p) => Some(p.task),
            Self::ProgressUpdate(p) => p.task,
            Self::ResearchFinding(p) => p.task,
            Self::ImplementationNote(p) => p.task,
            Self::Question(p) => p.task,
            Self::Blocker(p) => p.task,
            Self::ReviewRequest(p) => p.task,
            Self::ReviewResult(p) => p.task,
            Self::ApprovalRequest(p) => p.task,
            Self::ApprovalDecision(p) => p.task,
            Self::CompletionReport(p) => p.task,
            Self::Escalation(p) => p.task,
            Self::HandoverNotice(p) => p.task,
            Self::Chat | Self::Announcement(_) | Self::SystemNotice(_) => None,
        }
    }

    /// One compact line with the machine-relevant facts of a structured
    /// message, for digests and summaries. `None` for kinds whose body is the
    /// whole content.
    pub fn headline(&self) -> Option<String> {
        fn list(label: &str, items: &[String]) -> String {
            if items.is_empty() {
                String::new()
            } else {
                format!("; {label}: {}", items.join(" | "))
            }
        }
        Some(match self {
            Self::Chat => return None,
            Self::TaskAssignment(p) => format!(
                "assigned \"{}\" to employee:{}",
                p.title,
                short(&p.assignee.to_string())
            ),
            Self::ProgressUpdate(p) => match p.percent_complete {
                Some(pc) => format!("{pc}% - {}{}", p.summary, list("next", &p.next_steps)),
                None => format!("{}{}", p.summary, list("next", &p.next_steps)),
            },
            Self::ResearchFinding(p) => {
                format!("{}: {}{}", p.topic, p.finding, list("sources", &p.sources))
            }
            Self::ImplementationNote(p) => format!(
                "{}{}{}",
                p.summary,
                list("files", &p.files),
                list("decisions", &p.decisions)
            ),
            Self::Question(p) => format!(
                "{}{}",
                p.question,
                if p.blocking { " (blocking)" } else { "" }
            ),
            Self::Blocker(p) => match &p.needs {
                Some(n) => format!("{}; needs: {n}", p.description),
                None => p.description.clone(),
            },
            Self::ReviewRequest(p) => format!(
                "review requested from {}: {}{}",
                p.reviewer,
                p.summary,
                list("artifacts", &p.artifacts)
            ),
            Self::ReviewResult(p) => {
                format!(
                    "{}{}",
                    if p.approved {
                        "approved"
                    } else {
                        "changes requested"
                    },
                    list("findings", &p.findings)
                )
            }
            Self::ApprovalRequest(p) => {
                format!("approval requested from {}: {}", p.approver, p.action)
            }
            Self::ApprovalDecision(p) => {
                let verdict = if p.approved { "approved" } else { "rejected" };
                if p.comment.is_empty() {
                    format!("{verdict} by {}", p.decided_by)
                } else {
                    format!("{verdict} by {}: {}", p.decided_by, p.comment)
                }
            }
            Self::CompletionReport(p) => format!(
                "{}{}{}",
                p.summary,
                list("deliverables", &p.deliverables),
                list("evidence", &p.evidence)
            ),
            Self::Escalation(p) => format!("escalated to {}: {}", p.to, p.reason),
            Self::HandoverNotice(p) => format!(
                "model switched {} -> {} (run {}): {}",
                p.from_model, p.to_model, p.run_id, p.reason
            ),
            Self::Announcement(p) => p.title.clone(),
            Self::SystemNotice(p) => p.code.clone()?,
        })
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
mod tests {
    use super::*;

    #[test]
    fn kind_names_match_serde() {
        for k in MessageKind::ALL {
            assert_eq!(
                serde_json::to_value(k).unwrap(),
                serde_json::Value::String(k.as_str().into())
            );
            assert_eq!(MessageKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(MessageKind::parse("nope"), None);
    }

    #[test]
    fn chat_payload_stores_null_and_rebuilds() {
        assert_eq!(
            MessagePayload::Chat.data().unwrap(),
            serde_json::Value::Null
        );
        assert_eq!(
            MessagePayload::from_parts(MessageKind::Chat, serde_json::Value::Null).unwrap(),
            MessagePayload::Chat
        );
    }

    #[test]
    fn mismatched_payload_data_is_an_error() {
        let r = MessagePayload::from_parts(
            MessageKind::ReviewResult,
            serde_json::json!({"nonsense": true}),
        );
        assert!(r.is_err());
        assert!(
            MessagePayload::from_parts(MessageKind::Escalation, serde_json::Value::Null).is_err()
        );
    }
}
