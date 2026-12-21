//! "Remember this as a lesson?" on a person's own message. Nothing is learned
//! from a message without that press, and no model is asked what was meant.

use super::{CHAT_REPLY_KIND, speaker};
use crate::AppCore;
use aai_comms::CommsError;
use aai_core::id::{EmployeeId, MessageId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Decision, Resource};
use aai_tasks::Actor as TaskActor;
use aai_workforce::{ChatCorrection, ChatWork, LearnedId};
use serde::Serialize;
use serde_json::json;

/// What the conversation needs to offer the button.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChatLessons {
    /// Off while the employee's learning is, or for a person who may not
    /// change what the employee is told.
    pub offered: bool,
    /// Finished work a message can be about, latest first.
    pub work: Vec<ChatWork>,
    /// Messages that are lessons already.
    pub remembered: Vec<String>,
}

impl AppCore {
    /// Which messages to this employee can become a lesson.
    pub async fn chat_lessons(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<ChatLessons> {
        let to = self.chat_employee(actor, employee).await?;
        let resource = Resource::Employee {
            company: to.company_id,
            employee: Some(employee),
        };
        let may = matches!(
            self.security
                .authorize(actor, Action::EmployeeUpdate, &resource)
                .await?,
            Decision::Allow
        );
        if !may || !self.learning.learns(employee).await? {
            return Ok(ChatLessons::default());
        }
        Ok(ChatLessons {
            offered: true,
            work: self.learning.chat_work(employee, CHAT_REPLY_KIND).await?,
            remembered: self.learning.remembered_messages(employee).await?,
        })
    }

    /// Keep what `actor` wrote as a lesson, in the words they saved. Human
    /// only, authorised and audited like every other decision on a lesson.
    pub async fn chat_lesson_add(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        message: MessageId,
        task: TaskId,
        text: &str,
    ) -> CoreResult<LearnedId> {
        let to = self.chat_employee(actor, employee).await?;
        let me = speaker(actor)?;
        let not_theirs =
            || CoreError::Invalid("only your own message in this conversation can be used".into());
        let channel = self
            .comms
            .find_direct_channel(me, employee.into())
            .await?
            .ok_or_else(not_theirs)?;
        let said = match self.comms.get_message(message, me).await {
            Ok(m) if m.channel_id == channel.id && m.author == me => m,
            Ok(_)
            | Err(
                CommsError::NotFound { .. }
                | CommsError::NotAMember { .. }
                | CommsError::PermissionDenied(_),
            ) => return Err(not_theirs()),
            Err(e) => return Err(e.into()),
        };
        let id = message.to_string();
        let checks = [(
            Action::EmployeeUpdate,
            Resource::Employee {
                company: to.company_id,
                employee: Some(employee),
            },
            json!({ "learned": "from_chat", "message_id": id, "task_id": task }),
        )];
        let correction = ChatCorrection {
            employee,
            message: &id,
            said_at: said.created_at,
            task,
            text,
        };
        self.audited(
            actor,
            &checks,
            self.learning
                .learn_from_chat(TaskActor::Owner, CHAT_REPLY_KIND, &correction),
        )
        .await
    }
}
