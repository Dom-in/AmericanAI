//! Team channels and announcements of a signed-in person: make a channel
//! with chosen members, change or archive it, write in it, announce to a
//! company.
//!
//! Each call is authorised as `employee.message` in the channel's company
//! and put on record like a chat message, without its words. Nothing here
//! starts work: members get the message in their inbox and read it when
//! they work next (see [`super::news`]). It approves nothing either.

use super::record::RecordConversation;
use super::{MAX_CHAT_CHARS, chat_resource, text_facts};
use crate::AppCore;
use aai_comms::{
    Announcement, ChannelKind, Message, MessagePayload, NewChannel, NewMessage, Participant,
    RecordEntry, RecordScope,
};
use aai_core::id::{ChannelId, CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;

/// A channel as the person wants it.
#[derive(Debug, Clone, Deserialize)]
pub struct ChannelDraft {
    pub name: String,
    /// What it is for. Members are told it.
    #[serde(default)]
    pub topic: String,
    pub members: Vec<EmployeeId>,
}

impl AppCore {
    /// Make a team channel in `company`.
    pub async fn channel_create(
        &self,
        actor: &Actor,
        company: CompanyId,
        draft: &ChannelDraft,
    ) -> CoreResult<RecordConversation> {
        let (scope, _) = self.record_scope(actor, Some(company)).await?;
        require_members(&draft.members, &self.channel_staff(company).await?)?;
        let members = draft.members.iter().map(|e| Participant::Employee(*e));
        let channel = self
            .comms
            .create_channel(NewChannel {
                company_id: Some(company),
                kind: ChannelKind::Team,
                name: draft.name.clone(),
                topic: draft.topic.clone(),
                created_by: scope.reader,
                members: members.collect(),
            })
            .await?;
        let details = json!({
            "change": "channel_create", "channel_id": channel.id, "members": draft.members,
        });
        self.channel_record(actor, company, details).await;
        let entry = self.comms.record_entry(&scope, channel.id).await?;
        Ok(RecordConversation::of(entry, scope.reader))
    }

    /// Change the name, purpose and employees of a team channel. Whoever has
    /// left the company may stay listed; other people are not touched.
    pub async fn channel_update(
        &self,
        actor: &Actor,
        channel: ChannelId,
        draft: &ChannelDraft,
    ) -> CoreResult<RecordConversation> {
        let (scope, entry) = self.team_channel(actor, channel).await?;
        let now: HashSet<EmployeeId> = employees(&entry.members).collect();
        let wanted: HashSet<EmployeeId> = draft.members.iter().copied().collect();
        let joining: Vec<EmployeeId> = wanted.difference(&now).copied().collect();
        let leaving: Vec<EmployeeId> = now.difference(&wanted).copied().collect();
        if wanted.is_empty() {
            return Err(no_members());
        }
        if !joining.is_empty() {
            require_members(&joining, &self.channel_staff(entry.company).await?)?;
        }
        self.comms.rename_channel(channel, &draft.name).await?;
        self.comms.set_channel_topic(channel, &draft.topic).await?;
        for e in &joining {
            self.comms.add_member(channel, (*e).into()).await?;
        }
        for e in &leaving {
            self.comms.remove_member(channel, (*e).into()).await?;
        }
        let details = json!({
            "change": "channel_update", "channel_id": channel, "added": joining, "removed": leaving,
        });
        self.channel_record(actor, entry.company, details).await;
        let entry = self.comms.record_entry(&scope, channel).await?;
        Ok(RecordConversation::of(entry, scope.reader))
    }

    /// Archive a team channel (it can be read, nobody can write in it) or
    /// open it again.
    pub async fn channel_set_archived(
        &self,
        actor: &Actor,
        channel: ChannelId,
        archived: bool,
    ) -> CoreResult<()> {
        let (_, entry) = self.team_channel(actor, channel).await?;
        let change = if archived {
            self.comms.archive_channel(channel).await?;
            "channel_archive"
        } else {
            self.comms.unarchive_channel(channel).await?;
            "channel_unarchive"
        };
        let details = json!({ "change": change, "channel_id": channel });
        self.channel_record(actor, entry.company, details).await;
        Ok(())
    }

    /// Write in a channel as the signed-in person. Every member who still
    /// works there gets it in their inbox. In the announcements that is
    /// everyone in the company.
    pub async fn channel_post(
        &self,
        actor: &Actor,
        channel: ChannelId,
        body: &str,
    ) -> CoreResult<Message> {
        let (scope, _) = self.record_scope(actor, None).await?;
        let entry = self.comms.record_entry(&scope, channel).await?;
        match entry.channel.kind {
            ChannelKind::Announcements => {
                return self.channel_announce(actor, entry.company, body).await;
            }
            ChannelKind::Direct | ChannelKind::Task(_) => {
                return Err(CoreError::Conflict(
                    "this conversation can only be read here".into(),
                ));
            }
            _ => {}
        }
        let staff = self.channel_staff(entry.company).await?;
        let readers: Vec<EmployeeId> = employees(&entry.members)
            .filter(|e| staff.contains(e))
            .collect();
        let message = NewMessage::chat(channel, scope.reader, body);
        self.post_to(actor, entry.company, &entry.members, message, &readers)
            .await
    }

    /// Tell everyone who works in `company` something.
    pub async fn channel_announce(
        &self,
        actor: &Actor,
        company: CompanyId,
        body: &str,
    ) -> CoreResult<Message> {
        let (scope, _) = self.record_scope(actor, Some(company)).await?;
        check_text(body)?;
        let mut everyone: Vec<EmployeeId> =
            self.channel_staff(company).await?.into_iter().collect();
        if everyone.is_empty() {
            return Err(CoreError::Conflict(
                "nobody works in this company yet".into(),
            ));
        }
        everyone.sort();
        let channel = self.comms.announcements_channel(company).await?;
        let members = self.comms.members(channel.id).await?;
        let members: Vec<Participant> = members.into_iter().map(|m| m.participant).collect();
        let title = body.trim().lines().next().unwrap_or_default();
        let payload = MessagePayload::Announcement(Announcement {
            title: super::context::cut(title, 120),
        });
        let message = NewMessage::structured(channel.id, scope.reader, body, payload);
        self.post_to(actor, company, &members, message, &everyone)
            .await
    }

    /// Store a message the actor may write, and put it on record.
    async fn post_to(
        &self,
        actor: &Actor,
        company: CompanyId,
        members: &[Participant],
        mut message: NewMessage,
        readers: &[EmployeeId],
    ) -> CoreResult<Message> {
        check_text(&message.body)?;
        let me = message.author;
        let channel = self.comms.channel(message.channel_id).await?;
        if channel.is_archived() {
            return Err(CoreError::Conflict(
                "this channel is archived; open it again to write in it".into(),
            ));
        }
        // The owner writes anywhere. Someone else who runs the company joins
        // the channel first, so that the members see who is there.
        if me != Participant::Owner && !members.contains(&me) {
            self.comms.add_member(channel.id, me).await?;
        }
        for e in readers {
            message = message.mention(*e);
        }
        let posted = self.comms.post(message).await?;
        let details = json!({
            "change": "send", "channel_id": posted.channel_id, "message_id": posted.id,
            "kind": posted.kind, "from": me.key(), "text": text_facts(&posted.body),
        });
        self.channel_record(actor, company, details).await;
        Ok(posted)
    }

    async fn team_channel(
        &self,
        actor: &Actor,
        channel: ChannelId,
    ) -> CoreResult<(RecordScope, RecordEntry)> {
        let (scope, _) = self.record_scope(actor, None).await?;
        let entry = self.comms.record_entry(&scope, channel).await?;
        if entry.channel.kind != ChannelKind::Team {
            return Err(CoreError::Conflict(
                "only a team channel can be changed".into(),
            ));
        }
        Ok((scope, entry))
    }

    async fn channel_staff(&self, company: CompanyId) -> CoreResult<HashSet<EmployeeId>> {
        let staff = self.org.list_employees(company, false).await?;
        Ok(staff
            .into_iter()
            .filter(aai_org::Employee::is_employed)
            .map(|e| e.id)
            .collect())
    }

    async fn channel_record(&self, actor: &Actor, company: CompanyId, details: serde_json::Value) {
        self.chat_record(actor, &chat_resource(company, None), details)
            .await;
    }
}

fn employees(members: &[Participant]) -> impl Iterator<Item = EmployeeId> {
    members.iter().filter_map(Participant::employee_id)
}

fn no_members() -> CoreError {
    CoreError::Invalid("choose at least one employee".into())
}

/// Only people who work in the channel's company can be its members. Someone
/// of another company reads like someone who does not exist.
fn require_members(wanted: &[EmployeeId], staff: &HashSet<EmployeeId>) -> CoreResult<()> {
    if wanted.is_empty() {
        return Err(no_members());
    }
    match wanted.iter().find(|e| !staff.contains(e)) {
        Some(stranger) => Err(CoreError::not_found("employee", stranger)),
        None => Ok(()),
    }
}

fn check_text(body: &str) -> CoreResult<()> {
    if body.trim().is_empty() {
        return Err(CoreError::Invalid("the message is empty".into()));
    }
    if body.chars().count() > MAX_CHAT_CHARS {
        return Err(CoreError::Invalid(format!(
            "the message is longer than {MAX_CHAT_CHARS} characters"
        )));
    }
    Ok(())
}
