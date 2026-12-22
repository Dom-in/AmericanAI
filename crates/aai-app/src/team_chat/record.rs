//! The Communication page: channels, announcements and what employees wrote
//! to each other, over the same message store as the conversations of the
//! parent module. Reading only; [`super::channels`] writes.
//!
//! Whoever may message the employees of a company (`employee.message`, role
//! and company scope) may read its record. The scope is applied inside the
//! queries of [`aai_comms::CommsService::record`]. Conversations between an
//! employee and another person are never part of it.

use super::{chat_resource, runs_with_tools, speaker};
use crate::AppCore;
use crate::ext_agents::staffed_on;
use aai_comms::{
    ChannelKind, LastMessage, Message, Participant, RecordEntry, RecordFilter, RecordPage,
    RecordScope,
};
use aai_core::CoreResult;
use aai_core::id::{ChannelId, CompanyId, EmployeeId, MessageId, TaskId};
use aai_org::Company;
use aai_security::{Action, Actor};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Conversations in one list unless more are asked for.
const LIST: u32 = 100;
const PAGE: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    /// Between two people.
    Direct,
    /// A channel with chosen members (also of a department or project).
    Channel,
    Announcements,
    /// The discussion of a task.
    Task,
}

impl RecordKind {
    fn of(kind: ChannelKind) -> Self {
        match kind {
            ChannelKind::Direct => Self::Direct,
            ChannelKind::Team | ChannelKind::Department(_) | ChannelKind::Project(_) => {
                Self::Channel
            }
            ChannelKind::Announcements => Self::Announcements,
            ChannelKind::Task(_) => Self::Task,
        }
    }

    fn tags(self) -> Vec<&'static str> {
        match self {
            Self::Direct => vec!["direct"],
            Self::Channel => vec!["team", "department", "project"],
            Self::Announcements => vec!["announcements"],
            Self::Task => vec!["task"],
        }
    }
}

/// What to show; everything left out means all.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecordQuery {
    pub company: Option<CompanyId>,
    /// Only conversations this employee is in or has written in.
    pub employee: Option<EmployeeId>,
    pub kind: Option<RecordKind>,
    /// Also archived channels.
    pub archived: bool,
    pub limit: Option<u32>,
}

/// Someone who works or worked in a company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordPerson {
    pub id: EmployeeId,
    pub name: String,
    pub title: String,
    pub retired: bool,
    /// False when channel messages do not reach them: they work through an
    /// AI app of another company, or may use no tools.
    pub reads_channels: bool,
    /// Channels do not reach them only because they were given nothing: the
    /// owner can change that (`AppCore::unasked_set`).
    pub could_read: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordCompany {
    pub id: CompanyId,
    pub name: String,
    pub people: Vec<RecordPerson>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordConversation {
    pub channel_id: ChannelId,
    pub company_id: CompanyId,
    pub kind: RecordKind,
    /// A channel's name; empty for the kinds that have none.
    pub name: String,
    /// What a channel is for, in the words of whoever made it.
    pub topic: String,
    pub task_id: Option<TaskId>,
    pub task_title: Option<String>,
    pub members: Vec<Participant>,
    pub last_message: Option<LastMessage>,
    pub unread: u64,
    pub archived: bool,
    /// The person's own conversation with an employee: it goes on in Chat.
    pub chat_with: Option<EmployeeId>,
    /// Whether the person can write here.
    pub can_write: bool,
    /// Whether its name, members and archive can be changed.
    pub can_edit: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordList {
    /// Every company the person may see, whatever the filter.
    pub companies: Vec<RecordCompany>,
    /// The newest message first.
    pub conversations: Vec<RecordConversation>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordThread {
    pub conversation: RecordConversation,
    /// Oldest first.
    pub messages: Vec<Message>,
    /// In the direction read: older ones, or newer ones after `after`.
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordHits {
    /// Newest first.
    pub messages: Vec<Message>,
    /// The conversations they are in.
    pub conversations: Vec<RecordConversation>,
    pub has_more: bool,
}

impl RecordConversation {
    pub(super) fn of(e: RecordEntry, me: Participant) -> Self {
        let kind = RecordKind::of(e.channel.kind);
        let archived = e.channel.is_archived();
        let own = kind == RecordKind::Direct && e.members.contains(&me);
        Self {
            channel_id: e.channel.id,
            company_id: e.company,
            kind,
            name: match kind {
                RecordKind::Channel => e.channel.name,
                _ => String::new(),
            },
            topic: match kind {
                RecordKind::Channel => e.channel.topic,
                _ => String::new(),
            },
            task_id: match e.channel.kind {
                ChannelKind::Task(id) => Some(id),
                _ => None,
            },
            task_title: e.task_title,
            chat_with: own
                .then(|| e.members.iter().find_map(Participant::employee_id))
                .flatten(),
            members: e.members,
            last_message: e.last,
            unread: e.unread,
            archived,
            can_write: matches!(kind, RecordKind::Channel | RecordKind::Announcements) && !archived,
            can_edit: e.channel.kind == ChannelKind::Team,
            created_at: e.channel.created_at,
        }
    }
}

impl AppCore {
    /// The companies whose record `actor` asks for, checked, and all of
    /// those they may ask for.
    pub(super) async fn record_scope(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<(RecordScope, Vec<Company>)> {
        let all = self.chat_companies(actor).await?;
        let companies = match company {
            Some(id) => {
                self.security
                    .require(actor, Action::EmployeeMessage, &chat_resource(id, None))
                    .await?;
                vec![id]
            }
            None => all.iter().map(|c| c.id).collect(),
        };
        let reader = speaker(actor)?;
        Ok((RecordScope { reader, companies }, all))
    }

    /// The conversations `actor` may look back on, and who is in the
    /// companies.
    pub async fn communication_list(
        &self,
        actor: &Actor,
        query: &RecordQuery,
    ) -> CoreResult<RecordList> {
        let (scope, all) = self.record_scope(actor, query.company).await?;
        let (found, has_more) = self
            .comms
            .record(&scope, &filter(query), query.limit.unwrap_or(LIST))
            .await?;
        let mut companies = Vec::with_capacity(all.len());
        for c in all {
            companies.push(RecordCompany {
                people: self.record_people(c.id).await?,
                id: c.id,
                name: c.name,
            });
        }
        Ok(RecordList {
            companies,
            conversations: found
                .into_iter()
                .map(|e| RecordConversation::of(e, scope.reader))
                .collect(),
            has_more,
        })
    }

    async fn record_people(&self, company: CompanyId) -> CoreResult<Vec<RecordPerson>> {
        let mut people = Vec::new();
        for e in self.org.list_employees(company, true).await? {
            let retired = !e.is_employed();
            // Someone who works through another company's AI app uses none of ours.
            let ours = !retired && staffed_on(&self.db, e.id).await?.is_none();
            let reads_channels = ours && runs_with_tools(&self.org, &e).await?;
            let holds = e
                .profile
                .tool_permissions
                .iter()
                .any(|t| t == aai_org::tools::MESSAGE_SEND);
            let could_read =
                ours && !reads_channels && !(e.profile.model_policy.requires_tools && holds);
            people.push(RecordPerson {
                id: e.id,
                name: e.name,
                title: e.title,
                retired,
                reads_channels,
                could_read,
            });
        }
        Ok(people)
    }

    /// Part of one conversation. Reading marks nothing as read.
    pub async fn communication_page(
        &self,
        actor: &Actor,
        channel: ChannelId,
        page: RecordPage,
        limit: Option<u32>,
    ) -> CoreResult<RecordThread> {
        let (scope, _) = self.record_scope(actor, None).await?;
        let entry = self.comms.record_entry(&scope, channel).await?;
        let got = self
            .comms
            .record_messages(&scope, channel, page, limit.unwrap_or(PAGE))
            .await?;
        Ok(RecordThread {
            conversation: RecordConversation::of(entry, scope.reader),
            messages: got.messages,
            has_more: got.has_more,
        })
    }

    /// Messages with every word of `text`, newest first. `before` goes on
    /// after the last message of the page before.
    pub async fn communication_search(
        &self,
        actor: &Actor,
        text: &str,
        query: &RecordQuery,
        before: Option<MessageId>,
    ) -> CoreResult<RecordHits> {
        let (scope, _) = self.record_scope(actor, query.company).await?;
        let limit = query.limit.unwrap_or(PAGE);
        let (messages, has_more) = self
            .comms
            .record_search(&scope, &filter(query), text, before, limit)
            .await?;
        let mut seen = HashSet::new();
        let mut conversations = Vec::new();
        for m in &messages {
            if seen.insert(m.channel_id) {
                let entry = self.comms.record_entry(&scope, m.channel_id).await?;
                conversations.push(RecordConversation::of(entry, scope.reader));
            }
        }
        Ok(RecordHits {
            messages,
            conversations,
            has_more,
        })
    }

    /// Mark a channel read up to and including `upto`, where the person is a
    /// member. Direct conversations are marked in Chat.
    pub async fn communication_mark_read(
        &self,
        actor: &Actor,
        channel: ChannelId,
        upto: MessageId,
    ) -> CoreResult<()> {
        let (scope, _) = self.record_scope(actor, None).await?;
        let entry = self.comms.record_entry(&scope, channel).await?;
        if entry.channel.kind != ChannelKind::Direct && entry.members.contains(&scope.reader) {
            self.comms
                .mark_read(channel, scope.reader, Some(upto))
                .await?;
        }
        Ok(())
    }
}

fn filter(q: &RecordQuery) -> RecordFilter {
    RecordFilter {
        person: q.employee.map(Participant::Employee),
        kinds: q.kind.map(RecordKind::tags).unwrap_or_default(),
        include_archived: q.archived,
    }
}
