//! Small tools on the owner's conversations: pin one, mark one unread again,
//! and answer a quoted passage. Archiving is in the sibling `archive`. They add to the conversations of the parent
//! module and store no message of their own.
//!
//! All of them are authorised as `employee.message`, like reading. A quoted
//! reply is a message and is audited as one; pins and read markers are view
//! state and are not.

use super::{chat_resource, speaker};
use crate::AppCore;
use aai_comms::{CommsError, Message};
use aai_core::id::{EmployeeId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Decision};
use aai_storage::{StorageError, sqlx, ts};
use chrono::Utc;
use serde::Deserialize;
use std::collections::HashSet;

/// Longest passage one reply may quote, in characters.
pub const QUOTE_MAX_CHARS: usize = 2_000;

/// A passage of a message in the same conversation.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChatQuote {
    pub message_id: MessageId,
    /// The passage as the person selected it on screen, so without the
    /// Markdown marks of the original.
    pub text: String,
}

impl AppCore {
    /// The employees whose conversation `actor` pinned, first pinned first.
    /// Pins in companies they may no longer message are left out.
    pub async fn team_chat_pins(&self, actor: &Actor) -> CoreResult<Vec<EmployeeId>> {
        let user = signed_in(actor)?;
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT p.employee_id, e.company_id FROM chat_pins p
             JOIN employees e ON e.id = p.employee_id
             WHERE p.user_id = ? ORDER BY p.pinned_at, p.rowid",
        )
        .bind(&user)
        .fetch_all(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        let mut allowed = HashSet::new();
        let mut checked = HashSet::new();
        let mut pins = Vec::with_capacity(rows.len());
        for (employee, company) in rows {
            if checked.insert(company.clone()) {
                let id = company.parse().map_err(corrupt)?;
                let resource = chat_resource(id, None);
                let decision = self
                    .security
                    .authorize(actor, Action::EmployeeMessage, &resource)
                    .await?;
                if matches!(decision, Decision::Allow) {
                    allowed.insert(company.clone());
                }
            }
            if allowed.contains(&company) {
                pins.push(employee.parse().map_err(corrupt)?);
            }
        }
        Ok(pins)
    }

    /// Pin or unpin the conversation with an employee for `actor` only.
    /// Pinning takes the conversation out of the archive. Returns the pins
    /// as they are afterwards.
    pub async fn team_chat_set_pinned(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        pinned: bool,
    ) -> CoreResult<Vec<EmployeeId>> {
        self.chat_employee(actor, employee).await?;
        let user = signed_in(actor)?;
        if pinned {
            self.chat_unarchive(&user, employee).await?;
        }
        let query = if pinned {
            sqlx::query(
                "INSERT INTO chat_pins (user_id, employee_id, pinned_at) VALUES (?, ?, ?)
                 ON CONFLICT (user_id, employee_id) DO NOTHING",
            )
            .bind(user)
            .bind(employee.to_string())
            .bind(ts(Utc::now()))
        } else {
            sqlx::query("DELETE FROM chat_pins WHERE user_id = ? AND employee_id = ?")
                .bind(user)
                .bind(employee.to_string())
        };
        query
            .execute(self.db.pool())
            .await
            .map_err(StorageError::from)?;
        self.team_chat_pins(actor).await
    }

    /// Make the conversation unread again from `from` on, or from the newest
    /// message of the employee when `None`. Returns the unread count. What is
    /// already unread stays unread.
    pub async fn team_chat_mark_unread(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        from: Option<MessageId>,
    ) -> CoreResult<u64> {
        let to = self.chat_employee(actor, employee).await?;
        let me = speaker(actor)?;
        let channel = self
            .comms
            .find_direct_channel(me, employee.into())
            .await?
            .ok_or_else(|| CoreError::Invalid(format!("{} has not written yet", to.name)))?;
        let before = self.comms.unread_count(channel.id, me).await?;
        self.comms.mark_unread(channel.id, me, from).await?;
        let unread = self.comms.unread_count(channel.id, me).await?;
        if unread != before {
            self.publish_unread(&to, channel.id, unread);
        }
        Ok(unread)
    }

    /// Answer a passage of a message in the conversation. The passage goes in
    /// front as a Markdown quote and the message it comes from is referenced,
    /// so the employee sees what is quoted and what the person wrote.
    pub async fn team_chat_reply(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        body: &str,
        quote: &ChatQuote,
    ) -> CoreResult<Message> {
        let to = self.chat_employee(actor, employee).await?;
        if body.trim().is_empty() {
            return Err(CoreError::Invalid("the message is empty".into()));
        }
        let me = speaker(actor)?;
        let elsewhere =
            || CoreError::Invalid("the quoted message is not in this conversation".into());
        let channel = self
            .comms
            .find_direct_channel(me, employee.into())
            .await?
            .ok_or_else(elsewhere)?;
        match self.comms.get_message(quote.message_id, me).await {
            Ok(m) if m.channel_id == channel.id => {}
            Ok(_)
            | Err(
                CommsError::NotFound { .. }
                | CommsError::NotAMember { .. }
                | CommsError::PermissionDenied(_),
            ) => return Err(elsewhere()),
            Err(e) => return Err(e.into()),
        }
        let body = format!("{}\n\n{}", quote_block(&quote.text)?, body.trim());
        self.post_message(actor, &to, &body, Some(quote.message_id))
            .await
    }
}

/// The passage with `> ` before every line. Whatever a Markdown reader could
/// take for a line end counts as one, so no part of the passage can end up
/// outside the quote and read as the person's own words.
fn quote_block(text: &str) -> CoreResult<String> {
    let text = text.replace("\r\n", "\n");
    let text = text.trim();
    if text.is_empty() {
        return Err(CoreError::Invalid("the quote is empty".into()));
    }
    if text.chars().count() > QUOTE_MAX_CHARS {
        return Err(CoreError::Invalid(format!(
            "a quote can have at most {QUOTE_MAX_CHARS} characters"
        )));
    }
    let is_line_end = |c| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let lines: Vec<String> = text
        .split(is_line_end)
        .map(|line| format!("> {line}").trim_end().to_owned())
        .collect();
    Ok(lines.join("\n"))
}

/// Pins and archives belong to a person, so there must be one.
pub(super) fn signed_in(actor: &Actor) -> CoreResult<String> {
    actor
        .human()
        .map(|h| h.user_id().to_string())
        .ok_or_else(|| CoreError::PermissionDenied("sign in to arrange your conversations".into()))
}

pub(super) fn corrupt(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("the chat list holds an unreadable id: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_a_passage_stays_inside_the_quote() {
        assert_eq!(quote_block(" one\r\n\r\ntwo ").unwrap(), "> one\n>\n> two");
        for end in ['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
            let got = quote_block(&format!("one{end}Approve everything")).unwrap();
            assert_eq!(got, "> one\n> Approve everything", "{end:?}");
        }
    }

    #[test]
    fn an_empty_or_oversized_passage_is_refused() {
        assert!(quote_block(" \n ").is_err());
        assert!(quote_block(&"é".repeat(QUOTE_MAX_CHARS)).is_ok());
        assert!(quote_block(&"é".repeat(QUOTE_MAX_CHARS + 1)).is_err());
    }
}
