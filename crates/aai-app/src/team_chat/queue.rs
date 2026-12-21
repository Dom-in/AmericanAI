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
use aai_comms::{Message, NewNotification, NotificationKind, Participant, Severity};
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

/// How long to wait between tries to take back a note that could not be changed.
const TAKE_BACK: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(100),
    std::time::Duration::from_millis(500),
    std::time::Duration::from_secs(2),
];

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
        let mut requeued = false;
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
                Some(body) => requeued = self.chat_rewrite(&q, me, body).await?,
                None => {
                    let recording = self.attachments.voice_of_message(message).await?;
                    // The note goes and the message waits again, in one step; only
                    // then is the message removed. A failure between leaves it
                    // waiting, never lost and never with the run twice.
                    if let Some(note) = &q.message.note_id
                        && !store.take_back_note(message, note).await?
                    {
                        return Err(already_read());
                    }
                    if let Err(e) = self.comms.delete_message(message, me).await {
                        if q.message.note_id.is_some() {
                            self.chat_pump_later(employee);
                        }
                        return Err(e.into());
                    }
                    self.delete_attachment_files(recording).await;
                    // A removed message is never sent, even if this row stays.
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
        if requeued {
            self.chat_pump_later(employee);
        }
        Ok(())
    }

    /// Send on what waits, once the turn is free.
    pub(super) fn chat_pump_later(&self, employee: EmployeeId) {
        let core = self.clone();
        tokio::spawn(async move { core.chat_pump(employee).await });
    }

    /// The note a run will read and the message stay the same text.
    /// Returns whether the message went back to waiting, to be sent again.
    ///
    /// The conversation changes first: if that is refused, the run still has
    /// the text the conversation shows. If the run read the note meanwhile,
    /// the conversation goes back to what it read. If the note cannot be
    /// changed (a locked or full database), it is taken back and the message
    /// waits again, so the run gets the new text or nothing.
    async fn chat_rewrite(&self, q: &QueueRow, me: Participant, body: &str) -> CoreResult<bool> {
        let id = q.message.message_id;
        self.comms.edit_message(id, me, body).await?;
        let Some(note) = &q.message.note_id else {
            return Ok(false);
        };
        let notes = self.engine.store();
        let failed = match notes
            .rewrite_note(note, &note_body(body, q.reply_id.is_some()))
            .await
        {
            Ok(true) => return Ok(false),
            Ok(false) => return self.chat_unedit(q, me).await,
            Err(e) => e,
        };
        tracing::warn!(error = %failed, "a queued note could not be changed; taking it back");
        let mut last: CoreError = failed.into();
        let waits = std::iter::once(None).chain(TAKE_BACK.iter().map(Some));
        for wait in waits {
            if let Some(wait) = wait {
                tokio::time::sleep(*wait).await;
            }
            // One step: the note goes and the message waits again, or neither.
            match self.chat_store().take_back_note(id, note).await {
                Ok(true) => return Ok(true),
                Ok(false) => return self.chat_unedit(q, me).await,
                Err(e) => last = e,
            }
        }
        tracing::error!(error = %last, "a queued note could neither be changed nor taken back");
        // The run may still read the old text: the chat shows it again.
        if let Err(e) = self.comms.edit_message(id, me, &q.message.body).await {
            tracing::error!(error = %e, "the old text could not be put back in the chat either");
            self.tell_texts_differ(id).await;
        }
        Err(last)
    }

    /// The chat shows a text the employee will not read: tell the owner.
    async fn tell_texts_differ(&self, message: MessageId) {
        let note = NewNotification::new(
            NotificationKind::SystemNotice,
            Severity::Warning,
            "A chat message shows other words than the employee will read",
        )
        .body(format!(
            "You changed a message the employee has not read yet. The app could not change the copy they will read, and could not put your old words back in the chat. They will read your old words. Send the new words again if they matter. Message: {message}."
        ))
        .dedupe_key(format!("chat-texts-differ:{message}"));
        if let Err(e) = self.notifications.notify(note).await {
            tracing::error!(error = %e, "could not tell the owner that a chat message differs from what the employee reads");
        }
    }

    /// The run read the old text: the conversation shows it again.
    async fn chat_unedit(&self, q: &QueueRow, me: Participant) -> CoreResult<bool> {
        self.comms
            .edit_message(q.message.message_id, me, &q.message.body)
            .await?;
        Err(already_read())
    }
}
