//! What a person wrote and the employee has not read yet: shown in order,
//! and changed or removed until it is read.
//!
//! A message already handed to a run as a note is taken back first. When the
//! run reads it at that very moment, the reading wins and the change is
//! refused: what the employee read stays what the conversation shows.

use super::replies::note_body;
use super::speaker;
use super::store::{Delivery, HoldCause, QueueRow};
use super::{MAX_CHAT_CHARS, MessageDelivery, chat_resource, text_facts};
use crate::AppCore;
use aai_comms::{Message, Participant};
use aai_core::id::{EmployeeId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor};
use serde::Serialize;
use serde_json::json;

/// A message the employee has not read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueuedMessage {
    pub message_id: MessageId,
    pub body: String,
    /// `waiting`, `held` or `next_step`.
    pub state: MessageDelivery,
    pub reason: Option<String>,
    pub cause: Option<HoldCause>,
}

fn already_read() -> CoreError {
    CoreError::Conflict("the employee has already read it".into())
}

impl AppCore {
    /// The person's unread messages to `employee`, in the order they go out.
    pub(super) async fn chat_queue(
        &self,
        employee: EmployeeId,
        me: Participant,
    ) -> CoreResult<Vec<QueuedMessage>> {
        Ok(self
            .chat_store()
            .queue(employee, me)
            .await?
            .into_iter()
            .map(|q| QueuedMessage {
                state: match q.state {
                    Delivery::Waiting => MessageDelivery::Waiting,
                    Delivery::Held => MessageDelivery::Held,
                    _ => MessageDelivery::NextStep,
                },
                message_id: q.message.message_id,
                body: q.message.body,
                reason: q.reason,
                cause: q.cause,
            })
            .collect())
    }

    /// Change a message the employee has not read yet. It keeps its place.
    pub async fn team_chat_edit(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        message: MessageId,
        body: &str,
    ) -> CoreResult<Message> {
        if body.trim().is_empty() {
            return Err(CoreError::Invalid("the message is empty".into()));
        }
        if body.chars().count() > MAX_CHAT_CHARS {
            return Err(CoreError::Invalid(format!(
                "the message is longer than {MAX_CHAT_CHARS} characters"
            )));
        }
        self.chat_change(actor, employee, message, Some(body))
            .await?;
        Ok(self.comms.get_message(message, speaker(actor)?).await?)
    }

    /// Remove a message the employee has not read yet.
    pub async fn team_chat_remove(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        message: MessageId,
    ) -> CoreResult<()> {
        self.chat_change(actor, employee, message, None).await
    }

    async fn chat_change(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        message: MessageId,
        body: Option<&str>,
    ) -> CoreResult<()> {
        let to = self.chat_employee(actor, employee).await?;
        let me = speaker(actor)?;
        {
            let turn = self.chat.turn(employee);
            let _turn = turn.lock().await;
            let store = self.chat_store();
            let queue = store.queue(employee, me).await?;
            let Some(q) = queue.into_iter().find(|q| q.message.message_id == message) else {
                // Theirs, but read; or not theirs at all.
                self.comms.get_message(message, me).await?;
                return Err(already_read());
            };
            let resource = chat_resource(to.company_id, Some(employee));
            self.security
                .require(actor, Action::EmployeeMessage, &resource)
                .await?;
            match body {
                Some(body) => self.chat_rewrite(&q, me, body).await?,
                None => {
                    if let Some(note) = &q.message.note_id
                        && !self.engine.store().withdraw_note(note).await?
                    {
                        return Err(already_read());
                    }
                    if let Err(e) = self.comms.delete_message(message, me).await {
                        // Still there, but no longer with the run.
                        if q.message.note_id.is_some() {
                            store
                                .put_back(&[q.message], Delivery::Waiting, None)
                                .await?;
                        }
                        return Err(e.into());
                    }
                    store.forget(message).await?;
                }
            }
            // Recorded once done: a change refused as already read is not on record as made.
            let details = match body {
                Some(body) => {
                    json!({ "change": "edit", "message_id": message, "from": me.key(), "text": text_facts(body) })
                }
                None => json!({ "change": "remove", "message_id": message, "from": me.key() }),
            };
            self.chat_record(actor, &resource, details).await;
        }
        self.chat_changed(employee);
        Ok(())
    }

    /// The note a run will read and the message stay the same text.
    ///
    /// The conversation changes first: if that is refused, the run still has
    /// the text the conversation shows. If the run read the note meanwhile,
    /// the conversation goes back to what it read.
    async fn chat_rewrite(&self, q: &QueueRow, me: Participant, body: &str) -> CoreResult<()> {
        let id = q.message.message_id;
        self.comms.edit_message(id, me, body).await?;
        let Some(note) = &q.message.note_id else {
            return Ok(());
        };
        let rewritten = self
            .engine
            .store()
            .rewrite_note(note, &note_body(body, q.reply_id.is_some()))
            .await;
        if matches!(rewritten, Ok(true)) {
            return Ok(());
        }
        // Read already, or not rewritten: the conversation shows what the run has.
        self.comms.edit_message(id, me, &q.message.body).await?;
        Err(match rewritten {
            Err(e) => e.into(),
            Ok(_) => already_read(),
        })
    }
}
