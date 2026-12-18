//! Who a new message lands in the inbox of, and whether a mention reaches them.

use super::*;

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
    pub(super) async fn mention_access(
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
}

/// Whether a mentioned employee can be reached in a channel.
pub(super) enum MentionAccess {
    Reachable,
    /// May read the channel but must become a member first.
    Joins,
    Dropped(MentionDropReason),
}
