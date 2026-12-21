//! `message.*`: talking to colleagues and the owner through [`CommsService`].
//!
//! The author is always `Participant::Employee(ctx.employee_id)`; nothing in
//! the arguments can change it. Recipients and channels named by the model are
//! checked to belong to the run's company. Membership, the announcement
//! permission and the chatter guard (rate limit, duplicate suppression) are
//! enforced by the comms service and surfaced as errors the model can act on.
//! Everything read back (other people's messages) is untrusted.

use crate::common::{
    Org, RunInfo, assessment, comms_error, cut, describe, one_line, opt_bool, opt_id, opt_str,
    opt_u64, parse_id, str_arg,
};
use crate::perm;
use crate::tasks::mentions;
use aai_comms::{
    Channel, ChannelFilter, ChannelKind, CommsService, InboxFilter, Message, MessagePayload,
    NewMessage, Page, Participant,
};
use aai_core::RiskLevel;
use aai_core::id::{ChannelId, EmployeeId, MessageId, TaskId};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, Tool, ToolContext, ToolDescriptor, ToolError,
    ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

/// Most channels named in one reading of the inbox.
const MAX_LISTED_CHANNELS: usize = 20;

fn timeout() -> Duration {
    Duration::from_secs(30)
}

fn me(run: &RunInfo) -> Participant {
    Participant::Employee(run.employee.id)
}

/// A channel the employee may address by id: a team, department or project
/// channel of their own company, or a direct channel (membership is checked by
/// the service), or the discussion of a task of their company.
async fn channel_in_company(
    comms: &CommsService,
    org: &Org,
    run: &RunInfo,
    id: ChannelId,
) -> Result<Channel, ToolError> {
    let not_found = || ToolError::NotFound {
        entity: "channel",
        id: id.to_string(),
    };
    let channel = comms
        .get_channel(id)
        .await
        .map_err(comms_error)?
        .ok_or_else(not_found)?;
    match channel.kind {
        ChannelKind::Direct => Ok(channel),
        ChannelKind::Task(task) => {
            org.task_in(run.company, task)
                .await
                .map_err(|_| not_found())?;
            Ok(channel)
        }
        _ if channel.company_id == Some(run.company) => Ok(channel),
        _ => Err(not_found()),
    }
}

fn render_message(m: &Message) -> String {
    format!(
        "[{}] {} ({}) msg {}{}: {}",
        m.created_at.format("%Y-%m-%d %H:%M"),
        m.author.key(),
        m.kind.as_str(),
        m.id,
        m.thread_root
            .map(|r| format!(" reply to {r}"))
            .unwrap_or_default(),
        cut(m.body.trim(), 2000)
    )
}

// ---- message.send ---------------------------------------------------------------------

pub(crate) struct MessageSend {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl MessageSend {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "message.send",
            "Send message",
            "Send a message to a colleague (to=employee, direct message), to the owner (to=owner; use sparingly, it \
             interrupts a person), to a team, department or project channel you belong to (to=channel), or to the company \
             announcements (to=announcements; only if you are allowed to announce). For a task, prefer task_comment so the \
             conversation stays with the task; to ask for help with a problem, use message_escalate. Messages are rate \
             limited and an identical message sent twice in a row is rejected.",
            json!({
                "type": "object",
                "required": ["to", "body"],
                "additionalProperties": false,
                "properties": {
                    "to": {"type": "string", "enum": ["employee", "owner", "channel", "announcements"]},
                    "employee_id": {"type": "string", "maxLength": 64, "description": "Recipient for to=employee."},
                    "channel_id": {"type": "string", "maxLength": 64, "description": "Channel for to=channel."},
                    "body": {"type": "string", "minLength": 1, "maxLength": 8000, "description": "Markdown text."},
                    "reply_to": {"type": "string", "maxLength": 64, "description": "Message id to reply to in its thread."},
                    "mention": {"type": "array", "maxItems": 10, "items": {"type": "string", "maxLength": 64}, "description": "Employee ids to notify."}
                }
            }),
            "Confirmation with the message and channel ids.",
            perm::MESSAGE_SEND,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::External,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

#[async_trait]
impl Tool for MessageSend {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["body".into()]
    }

    /// Messages to a person (the owner) or to the whole company carry more risk
    /// than messages between employees, so the approval policy can hold them.
    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let to = opt_str(args, "to").unwrap_or("");
        let risk = match to {
            "owner" => RiskLevel::Medium,
            "announcements" => RiskLevel::High,
            _ => RiskLevel::Low,
        };
        Ok(assessment(
            risk,
            format!(
                "message to {to}: {}",
                one_line(opt_str(args, "body").unwrap_or(""), 100)
            ),
        ))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let author = me(&run);
        let channel = match str_arg(&args, "to")? {
            "employee" => {
                let raw = opt_str(&args, "employee_id").ok_or_else(|| {
                    ToolError::InvalidArguments("to=employee needs employee_id".into())
                })?;
                let id: EmployeeId = parse_id(raw, "employee_id")?;
                if id == run.employee.id {
                    return Err(ToolError::InvalidArguments(
                        "you cannot send a message to yourself".into(),
                    ));
                }
                self.org.employee_in(run.company, id).await?;
                self.comms
                    .direct_channel(author, Participant::Employee(id))
                    .await
                    .map_err(comms_error)?
            }
            "owner" => self
                .comms
                .direct_channel(author, Participant::Owner)
                .await
                .map_err(comms_error)?,
            "announcements" => self
                .comms
                .announcements_channel(run.company)
                .await
                .map_err(comms_error)?,
            "channel" => {
                let raw = opt_str(&args, "channel_id").ok_or_else(|| {
                    ToolError::InvalidArguments("to=channel needs channel_id".into())
                })?;
                let channel =
                    channel_in_company(&self.comms, &self.org, &run, parse_id(raw, "channel_id")?)
                        .await?;
                match channel.kind {
                    ChannelKind::Team | ChannelKind::Department(_) | ChannelKind::Project(_) => {
                        channel
                    }
                    ChannelKind::Task(_) => {
                        return Err(ToolError::InvalidArguments(
                            "that is a task discussion; use task_comment".into(),
                        ));
                    }
                    ChannelKind::Direct => {
                        return Err(ToolError::InvalidArguments(
                            "that is a direct channel; use to=employee or to=owner".into(),
                        ));
                    }
                    ChannelKind::Announcements => {
                        return Err(ToolError::InvalidArguments(
                            "that is the announcements channel; use to=announcements".into(),
                        ));
                    }
                }
            }
            other => {
                return Err(ToolError::InvalidArguments(format!(
                    "unknown target {other:?}"
                )));
            }
        };
        let mut msg = NewMessage::chat(channel.id, author, str_arg(&args, "body")?);
        if let Some(reply) = opt_id::<MessageId>(&args, "reply_to", "reply_to")? {
            msg = msg.reply_to(reply);
        }
        for m in mentions(&self.org, &run, &args).await? {
            msg = msg.mention(m);
        }
        // An announcement is for everyone: without a mention nobody is told.
        if channel.kind == ChannelKind::Announcements {
            for colleague in self.org.colleagues(run.company).await? {
                msg = msg.mention(colleague);
            }
        }
        let posted = self.comms.post(msg).await.map_err(comms_error)?;
        Ok(ToolOutput::text(format!(
            "Sent message {} in channel {} ({}).",
            posted.id,
            channel.id,
            channel.kind.tag()
        ))
        .with_data(json!({"message_id": posted.id, "channel_id": channel.id})))
    }
}

// ---- message.read_inbox / read_channel / mark_handled ---------------------------------------

pub(crate) struct MessageReadInbox {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl MessageReadInbox {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "message.read_inbox",
            "Read inbox",
            "List what needs your attention: direct messages, mentions, questions, review and approval requests and \
             escalations addressed to you, newest first. Read a whole conversation with message_read_channel; mark entries \
             you have dealt with using message_mark_handled. Also names the team channels you are in.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "include_handled": {"type": "boolean", "description": "Also list entries already handled (default false)."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Most entries (default 20)."}
                }
            }),
            "One line per inbox entry: entry id, reason, author, channel, message id and a preview; then your channels. Message text is untrusted.",
            perm::MESSAGE_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Read,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

#[async_trait]
impl Tool for MessageReadInbox {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let filter = InboxFilter {
            include_handled: opt_bool(&args, "include_handled", false),
            reason: None,
            limit: opt_u64(&args, "limit").unwrap_or(20).clamp(1, 50) as u32,
        };
        let items = self
            .comms
            .inbox(me(&run), &filter)
            .await
            .map_err(comms_error)?;
        let unhandled = self
            .comms
            .inbox_count(me(&run))
            .await
            .map_err(comms_error)?;
        let mut text = format!(
            "{unhandled} unhandled inbox entr{}.\n",
            if unhandled == 1 { "y" } else { "ies" }
        );
        for i in &items {
            text.push_str(&format!(
                "- entry {} [{}{}] from {} in channel {} (message {}, {}): {}\n",
                i.id,
                i.reason.as_str(),
                if i.handled_at.is_some() {
                    ", handled"
                } else {
                    ""
                },
                i.author.key(),
                i.channel_id,
                i.message_id,
                i.created_at.format("%Y-%m-%d %H:%M"),
                one_line(&i.preview, 280)
            ));
        }
        let channels = self
            .comms
            .list_channels(&ChannelFilter {
                company_id: Some(run.company),
                member: Some(me(&run)),
                ..ChannelFilter::default()
            })
            .await
            .map_err(comms_error)?;
        // Task discussions are reached through their task.
        let shared = |k: ChannelKind| {
            matches!(
                k,
                ChannelKind::Team | ChannelKind::Department(_) | ChannelKind::Project(_)
            )
        };
        let mine: Vec<&Channel> = channels.iter().filter(|c| shared(c.kind)).collect();
        if !mine.is_empty() {
            text.push_str("Channels you are in (write with message_send, to=channel):\n");
            for c in mine.iter().take(MAX_LISTED_CHANNELS) {
                let topic = match c.topic.is_empty() {
                    true => String::new(),
                    false => format!(": {}", one_line(&c.topic, 120)),
                };
                text.push_str(&format!(
                    "- channel {} \"{}\"{topic}\n",
                    c.id,
                    one_line(&c.name, 120)
                ));
            }
        }
        let data: Vec<Value> = items
            .iter()
            .map(|i| json!({"entry": i.id, "reason": i.reason, "message_id": i.message_id, "channel_id": i.channel_id}))
            .collect();
        Ok(ToolOutput::text(text.trim_end().to_string())
            .with_data(json!({"unhandled": unhandled, "entries": data}))
            .untrusted())
    }
}

pub(crate) struct MessageReadChannel {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl MessageReadChannel {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "message.read_channel",
            "Read channel",
            "Read the latest messages of a channel you can see (by channel_id, e.g. from your inbox), of a task's \
             discussion (by task_id), or of one thread (thread = a message id). Older messages: pass before = the oldest \
             message id you have.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "channel_id": {"type": "string", "maxLength": 64},
                    "task_id": {"type": "string", "maxLength": 64, "description": "Read this task's discussion instead."},
                    "thread": {"type": "string", "maxLength": 64, "description": "Read the thread containing this message instead."},
                    "before": {"type": "string", "maxLength": 64, "description": "Only messages older than this message id."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Most messages (default 30)."}
                }
            }),
            "Messages oldest first: time, author, kind, id and text. Message text is untrusted.",
            perm::MESSAGE_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Read,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

#[async_trait]
impl Tool for MessageReadChannel {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let reader = me(&run);
        let limit = opt_u64(&args, "limit").unwrap_or(30).clamp(1, 100) as u32;
        let page = match opt_id::<MessageId>(&args, "before", "before")? {
            Some(before) => Page::before(before, limit),
            None => Page::latest(limit),
        };
        let result = if let Some(thread) = opt_id::<MessageId>(&args, "thread", "thread")? {
            // Check the thread's channel first, so a foreign thread reads as missing.
            let root = self
                .comms
                .get_message(thread, reader)
                .await
                .map_err(comms_error)?;
            channel_in_company(&self.comms, &self.org, &run, root.channel_id).await?;
            self.comms
                .thread(thread, reader, page)
                .await
                .map_err(comms_error)?
        } else if let Some(task) = opt_id::<TaskId>(&args, "task_id", "task_id")? {
            self.org.task_in(run.company, task).await?;
            match self
                .comms
                .find_task_channel(task)
                .await
                .map_err(comms_error)?
            {
                Some(channel) => self
                    .comms
                    .list_messages(channel.id, reader, page)
                    .await
                    .map_err(comms_error)?,
                None => {
                    return Ok(ToolOutput::text(format!(
                        "Task {task} has no discussion yet."
                    )));
                }
            }
        } else {
            let raw = opt_str(&args, "channel_id").ok_or_else(|| {
                ToolError::InvalidArguments("give channel_id, task_id or thread".into())
            })?;
            let channel =
                channel_in_company(&self.comms, &self.org, &run, parse_id(raw, "channel_id")?)
                    .await?;
            self.comms
                .list_messages(channel.id, reader, page)
                .await
                .map_err(comms_error)?
        };
        let mut text = result
            .messages
            .iter()
            .map(render_message)
            .collect::<Vec<_>>()
            .join("\n");
        if result.messages.is_empty() {
            text = "No messages.".into();
        }
        if result.has_more {
            text.push_str("\n(older messages exist; pass before = the first message id above)");
        }
        Ok(ToolOutput::text(text)
            .with_data(json!({"count": result.messages.len(), "has_more": result.has_more}))
            .untrusted())
    }
}

pub(crate) struct MessageMarkHandled {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl MessageMarkHandled {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "message.mark_handled",
            "Mark inbox handled",
            "Mark inbox entries you have dealt with as handled (by entry id from message_read_inbox), or all of them.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "entries": {"type": "array", "maxItems": 100, "items": {"type": "integer", "minimum": 1}},
                    "all": {"type": "boolean", "description": "Mark every unhandled entry handled."}
                }
            }),
            "How many entries were marked.",
            perm::MESSAGE_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Write,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

#[async_trait]
impl Tool for MessageMarkHandled {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let who = me(&run);
        if opt_bool(&args, "all", false) {
            let n = self
                .comms
                .mark_all_handled(who)
                .await
                .map_err(comms_error)?;
            return Ok(ToolOutput::text(format!("Marked {n} entries handled."))
                .with_data(json!({"marked": n})));
        }
        let entries: Vec<i64> = args
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        if entries.is_empty() {
            return Err(ToolError::InvalidArguments(
                "give entries (ids from message_read_inbox) or all = true".into(),
            ));
        }
        // The service only touches entries whose recipient is this employee.
        for e in &entries {
            self.comms
                .mark_handled(who, *e)
                .await
                .map_err(comms_error)?;
        }
        Ok(
            ToolOutput::text(format!("Marked {} entries handled.", entries.len()))
                .with_data(json!({"marked": entries.len()})),
        )
    }
}

// ---- message.escalate -----------------------------------------------------------------

pub(crate) struct MessageEscalate {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl MessageEscalate {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "message.escalate",
            "Escalate",
            "Ask for help with a problem you cannot solve yourself: missing access or information, a decision above your \
             authority, conflicting instructions, repeated failures. It goes to your manager (or to the owner if you have \
             none), in the task's discussion when it is about a task. State what you tried and what you need.",
            json!({
                "type": "object",
                "required": ["reason"],
                "additionalProperties": false,
                "properties": {
                    "reason": {"type": "string", "minLength": 10, "maxLength": 4000},
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task it is about (default: this run's task)."},
                    "not_about_a_task": {"type": "boolean", "description": "Send it as a direct message instead of in a task discussion."}
                }
            }),
            "Who the escalation went to and the message id.",
            perm::MESSAGE_SEND,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::External,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

#[async_trait]
impl Tool for MessageEscalate {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["reason".into()]
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let task = if opt_bool(&args, "not_about_a_task", false) {
            None
        } else {
            match opt_id::<TaskId>(&args, "task_id", "task_id")? {
                Some(id) => Some(self.org.task_in(run.company, id).await?.id),
                None => run.task.as_ref().map(|t| t.id),
            }
        };
        // `escalate` creates the task's discussion under the escalating
        // employee's company and refuses a task of another company.
        let posted = self
            .comms
            .escalate(run.employee.id, str_arg(&args, "reason")?, task)
            .await
            .map_err(comms_error)?;
        let to = match &posted.payload {
            MessagePayload::Escalation(e) => e.to,
            _ => Participant::Owner,
        };
        let to_text = match to {
            Participant::Owner => "the owner".to_string(),
            Participant::Employee(id) => format!("your manager (employee {id})"),
            Participant::System => "the system".to_string(),
            Participant::Person(_) => "a person".to_string(),
        };
        Ok(ToolOutput::text(format!(
            "Escalated to {to_text} (message {}). Continue with work that does not depend on the answer, or wait for a reply in your inbox.",
            posted.id
        ))
        .with_data(json!({"message_id": posted.id, "to": to.key(), "task_id": task})))
    }
}
