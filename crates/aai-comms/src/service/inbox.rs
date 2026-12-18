//! Per-participant inbox and escalation routing.
//!
//! The inbox answers "what needs my attention": messages that mention a
//! participant, direct messages, and structured requests addressed to them.
//! There is at most one entry per (recipient, message); when several reasons
//! apply the most specific one is recorded.

use super::{CommsService, count_u64, parse_id, parse_opt_ts};
use crate::channel::{Channel, ChannelKind};
use crate::error::{CommsError, CommsResult};
use crate::message::{Escalation, Message, MessageKind, MessagePayload, NewMessage, References};
use crate::participant::Participant;
use aai_core::id::{ChannelId, EmployeeId, MessageId, TaskId};
use aai_core::{Event, EventKind};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

/// Why a message is in someone's inbox. Ordered from least to most specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxReason {
    DirectMessage,
    Mention,
    Question,
    TaskAssignment,
    ReviewRequest,
    ApprovalRequest,
    Escalation,
}

impl InboxReason {
    pub const ALL: [InboxReason; 7] = [
        Self::DirectMessage,
        Self::Mention,
        Self::Question,
        Self::TaskAssignment,
        Self::ReviewRequest,
        Self::ApprovalRequest,
        Self::Escalation,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DirectMessage => "direct_message",
            Self::Mention => "mention",
            Self::Question => "question",
            Self::TaskAssignment => "task_assignment",
            Self::ReviewRequest => "review_request",
            Self::ApprovalRequest => "approval_request",
            Self::Escalation => "escalation",
        }
    }

    fn parse(s: &str) -> CommsResult<Self> {
        Self::ALL
            .into_iter()
            .find(|r| r.as_str() == s)
            .ok_or_else(|| CommsError::corrupt(format!("inbox reason {s:?}")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    pub id: i64,
    pub recipient: Participant,
    pub reason: InboxReason,
    pub message_id: MessageId,
    pub channel_id: ChannelId,
    pub author: Participant,
    pub kind: MessageKind,
    /// Start of the message body (at most 280 characters).
    pub preview: String,
    pub created_at: DateTime<Utc>,
    pub handled_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct InboxFilter {
    /// Also return entries already marked handled.
    pub include_handled: bool,
    pub reason: Option<InboxReason>,
    /// Clamped to 1..=500; `0` means 100.
    pub limit: u32,
}

/// An inbox row just written, before it is joined with its message.
pub(crate) struct NewInboxEntry {
    pub id: i64,
    pub recipient: Participant,
    pub reason: InboxReason,
}

impl NewInboxEntry {
    pub(crate) fn into_item(self, message: &Message) -> InboxItem {
        InboxItem {
            id: self.id,
            recipient: self.recipient,
            reason: self.reason,
            message_id: message.id,
            channel_id: message.channel_id,
            author: message.author,
            kind: message.kind,
            preview: preview(&message.body),
            created_at: message.created_at,
            handled_at: None,
        }
    }
}

const PREVIEW_CHARS: usize = 280;

fn preview(body: &str) -> String {
    body.chars().take(PREVIEW_CHARS).collect()
}

const INBOX_SELECT: &str = "SELECT i.id, i.recipient, i.reason, i.message_id, i.channel_id, i.created_at, i.handled_at, \
     m.author, m.kind, m.body \
     FROM comms_inbox i JOIN comms_messages m ON m.id = i.message_id";

/// Why a mention was left out of a posted message.
///
/// Deliberately coarse: it tells the author that the mention could not be
/// delivered and the kind of reason, never anything about the mentioned
/// employee's own company or channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MentionDropReason {
    /// The mentioned employee belongs to another company than the channel.
    OtherCompany,
    /// The channel's or the employee's company is unknown, so access cannot
    /// be established (the company boundary fails closed).
    CompanyUnknown,
    /// A direct conversation stays between its two members.
    PrivateConversation,
}

impl MentionDropReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OtherCompany => "other_company",
            Self::CompanyUnknown => "company_unknown",
            Self::PrivateConversation => "private_conversation",
        }
    }
}

/// A mention that was removed from a message instead of failing the post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedMention {
    pub employee: EmployeeId,
    pub reason: MentionDropReason,
}

/// What [`CommsService::post_with_outcome`] did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostOutcome {
    pub message: Message,
    /// Mentions that were not delivered, in the order they were given. They
    /// are also absent from the stored message's references.
    pub dropped_mentions: Vec<DroppedMention>,
}

/// Who a message reaches, as decided before it is written.
pub(crate) struct Recipients {
    pub inbox: Vec<(Participant, InboxReason)>,
    /// Mentioned employees who may read the channel but are not members yet;
    /// they join in the same transaction as the message.
    pub joiners: Vec<Participant>,
    pub dropped: Vec<DroppedMention>,
}

/// Whether a mentioned employee can be reached in a channel.
enum MentionAccess {
    Reachable,
    /// May read the channel but must become a member first.
    Joins,
    Dropped(MentionDropReason),
}

impl CommsService {
    /// Who must be told about a message, and why.
    ///
    /// Mentions never fail a post. A mentioned employee who may read the
    /// channel (a member; for a task discussion or a company channel, any
    /// employee of its company) is told, joining the channel if needed. Anyone
    /// else (another company, an unknown company, outside a direct
    /// conversation) is dropped from the mentions and reported in
    /// [`Recipients::dropped`]; they get no inbox entry and no membership.
    ///
    /// Structured requests are stricter: the addressee of an escalation,
    /// approval, review, assignment or question must be able to read the
    /// message where it is posted, or the post fails, because silently
    /// losing a request is worse than refusing it.
    pub(crate) async fn inbox_recipients(
        &self,
        channel: &Channel,
        author: Participant,
        payload: &MessagePayload,
        references: &References,
    ) -> CommsResult<Recipients> {
        let mut out: Vec<(Participant, InboxReason)> = Vec::new();
        let add =
            |out: &mut Vec<(Participant, InboxReason)>, who: Participant, reason: InboxReason| {
                if who == author || who == Participant::System {
                    return;
                }
                match out.iter_mut().find(|(p, _)| *p == who) {
                    Some(existing) => existing.1 = existing.1.max(reason),
                    None => out.push((who, reason)),
                }
            };
        match payload {
            MessagePayload::Escalation(p) => add(&mut out, p.to, InboxReason::Escalation),
            MessagePayload::ApprovalRequest(p) => {
                add(&mut out, p.approver, InboxReason::ApprovalRequest)
            }
            MessagePayload::ReviewRequest(p) => {
                add(&mut out, p.reviewer, InboxReason::ReviewRequest)
            }
            MessagePayload::TaskAssignment(p) => add(
                &mut out,
                Participant::Employee(p.assignee),
                InboxReason::TaskAssignment,
            ),
            MessagePayload::Question(p) => {
                if let Some(to) = p.addressed_to {
                    add(&mut out, to, InboxReason::Question);
                }
            }
            _ => {}
        }
        if channel.kind == ChannelKind::Direct {
            for member in self.members(channel.id).await? {
                add(&mut out, member.participant, InboxReason::DirectMessage);
            }
        }
        // Everyone addressed so far must be able to read the message.
        for (who, _) in &out {
            if matches!(who, Participant::Employee(_)) {
                if matches!(channel.kind, ChannelKind::Task(_)) {
                    self.ensure_can_read(channel, *who).await?;
                } else {
                    self.ensure_member(channel.id, *who).await?;
                }
            }
        }
        let mut joiners = Vec::new();
        let mut dropped = Vec::new();
        for employee in &references.mentions {
            let who = Participant::Employee(*employee);
            if who == author || out.iter().any(|(p, _)| *p == who) {
                add(&mut out, who, InboxReason::Mention);
                continue;
            }
            match self.mention_access(channel, *employee).await? {
                MentionAccess::Reachable => add(&mut out, who, InboxReason::Mention),
                MentionAccess::Joins => {
                    add(&mut out, who, InboxReason::Mention);
                    joiners.push(who);
                }
                MentionAccess::Dropped(reason) => dropped.push(DroppedMention {
                    employee: *employee,
                    reason,
                }),
            }
        }
        Ok(Recipients {
            inbox: out,
            joiners,
            dropped,
        })
    }

    /// Whether a mentioned employee may read `channel`, and if so whether
    /// they must join it first. Never reveals anything to the author beyond
    /// the coarse [`MentionDropReason`].
    async fn mention_access(
        &self,
        channel: &Channel,
        employee: EmployeeId,
    ) -> CommsResult<MentionAccess> {
        let who = Participant::Employee(employee);
        let channel_company = match channel.kind {
            ChannelKind::Direct => {
                return Ok(if self.is_member(channel.id, who).await? {
                    MentionAccess::Reachable
                } else {
                    MentionAccess::Dropped(MentionDropReason::PrivateConversation)
                });
            }
            // A task discussion is open to the task's company; posting joins
            // every recipient (see `write_message`).
            ChannelKind::Task(task) => match channel.company_id {
                Some(c) => Some(c),
                None => self.task_company(task).await?,
            },
            ChannelKind::Team
            | ChannelKind::Department(_)
            | ChannelKind::Project(_)
            | ChannelKind::Announcements => {
                if self.is_member(channel.id, who).await? {
                    return Ok(MentionAccess::Reachable);
                }
                channel.company_id
            }
        };
        let Some(channel_company) = channel_company else {
            return Ok(MentionAccess::Dropped(MentionDropReason::CompanyUnknown));
        };
        match self.employee_company(employee).await? {
            None => Ok(MentionAccess::Dropped(MentionDropReason::CompanyUnknown)),
            Some(c) if c != channel_company => {
                Ok(MentionAccess::Dropped(MentionDropReason::OtherCompany))
            }
            Some(_) if matches!(channel.kind, ChannelKind::Task(_)) => Ok(MentionAccess::Reachable),
            Some(_) => Ok(MentionAccess::Joins),
        }
    }

    /// A participant's inbox, newest first. Unhandled entries only unless the filter says otherwise.
    pub async fn inbox(
        &self,
        participant: Participant,
        filter: &InboxFilter,
    ) -> CommsResult<Vec<InboxItem>> {
        let mut sql = format!("{INBOX_SELECT} WHERE i.recipient = ? AND m.deleted_at IS NULL");
        if !filter.include_handled {
            sql.push_str(" AND i.handled_at IS NULL");
        }
        if filter.reason.is_some() {
            sql.push_str(" AND i.reason = ?");
        }
        sql.push_str(" ORDER BY i.id DESC LIMIT ?");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(participant.key());
        if let Some(reason) = filter.reason {
            q = q.bind(reason.as_str());
        }
        let limit = if filter.limit == 0 {
            100
        } else {
            filter.limit.min(500)
        };
        let rows = q.bind(i64::from(limit)).fetch_all(self.pool()).await?;
        rows.iter().map(inbox_from_row).collect()
    }

    /// Number of unhandled inbox entries.
    pub async fn inbox_count(&self, participant: Participant) -> CommsResult<u64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM comms_inbox WHERE recipient = ? AND handled_at IS NULL",
        )
        .bind(participant.key())
        .fetch_one(self.pool())
        .await?;
        Ok(count_u64(n))
    }

    /// Mark one entry handled. Only its recipient can; handling twice is a no-op.
    pub async fn mark_handled(&self, participant: Participant, entry: i64) -> CommsResult<()> {
        let r = sqlx::query("UPDATE comms_inbox SET handled_at = COALESCE(handled_at, ?) WHERE id = ? AND recipient = ?")
            .bind(ts(self.now()))
            .bind(entry)
            .bind(participant.key())
            .execute(self.pool())
            .await?;
        if r.rows_affected() == 0 {
            return Err(CommsError::not_found("inbox entry", entry));
        }
        Ok(())
    }

    /// Mark everything in the inbox handled; returns how many entries changed.
    pub async fn mark_all_handled(&self, participant: Participant) -> CommsResult<u64> {
        let r = sqlx::query(
            "UPDATE comms_inbox SET handled_at = ? WHERE recipient = ? AND handled_at IS NULL",
        )
        .bind(ts(self.now()))
        .bind(participant.key())
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected())
    }

    /// Escalate a problem up the hierarchy.
    ///
    /// The recipient is the employee's manager according to the directory, or
    /// the owner when there is none. With a task the escalation is posted in
    /// that task's discussion (so the context stays with the task); without
    /// one it goes to the direct channel between the two. The recipient gets
    /// an inbox entry, and an `AgentRequestedHelp` event is published.
    pub async fn escalate(
        &self,
        from: EmployeeId,
        reason: &str,
        task: Option<TaskId>,
    ) -> CommsResult<Message> {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(CommsError::invalid("an escalation needs a reason"));
        }
        let author = Participant::Employee(from);
        let to = match self.directory().manager_of(from).await? {
            Some(manager) if manager != from => Participant::Employee(manager),
            _ => Participant::Owner,
        };
        let channel = match task {
            // The discussion is recorded under the escalating employee's
            // company; a task of another company is refused there.
            Some(task) => {
                let company = self.employee_company(from).await?.ok_or_else(|| {
                    CommsError::PermissionDenied(format!(
                        "employee {from} belongs to no known company and cannot escalate about a task"
                    ))
                })?;
                self.task_channel_for(task, company).await?
            }
            None => self.direct_channel(author, to).await?,
        };
        let payload = MessagePayload::Escalation(Escalation {
            from,
            to,
            reason: reason.to_string(),
            task,
        });
        let mut new = NewMessage::structured(channel.id, author, reason, payload);
        if let Some(task) = task {
            new = new.reference_task(task);
        }
        let message = self.post(new).await?;
        self.bus().publish(Event::new(
            EventKind::AgentRequestedHelp,
            format!(
                "Escalation to {}: {}",
                if to == Participant::Owner {
                    "the owner"
                } else {
                    "a manager"
                },
                preview(reason)
            ),
            serde_json::json!({
                "employee_id": from,
                "to": to.key(),
                "to_employee_id": to.employee_id(),
                "task_id": task,
                "channel_id": channel.id,
                "message_id": message.id,
                "reason": reason,
            }),
        ));
        Ok(message)
    }
}

fn inbox_from_row(r: &SqliteRow) -> CommsResult<InboxItem> {
    let message: String = r.get("message_id");
    let channel: String = r.get("channel_id");
    let kind: String = r.get("kind");
    let body: String = r.get("body");
    Ok(InboxItem {
        id: r.get("id"),
        recipient: Participant::from_key(r.get("recipient"))?,
        reason: InboxReason::parse(r.get("reason"))?,
        message_id: parse_id("message id", &message)?,
        channel_id: parse_id("channel id", &channel)?,
        author: Participant::from_key(r.get("author"))?,
        kind: MessageKind::parse(&kind)
            .ok_or_else(|| CommsError::corrupt(format!("message kind {kind:?}")))?,
        preview: preview(&body),
        created_at: parse_ts(r.get("created_at"))?,
        handled_at: parse_opt_ts(r.get("handled_at"))?,
    })
}
