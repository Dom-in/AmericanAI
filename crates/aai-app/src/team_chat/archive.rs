//! Archive a conversation: put it away from the person's chat list without
//! deleting a message. Like a pin it is view state of one signed-in person,
//! authorised as `employee.message` and not audited.
//!
//! An archived conversation comes back by itself when there is something
//! newer than the archive (a message from either side) or when the employee
//! waits for the person, so an approval or a question never stays out of
//! sight. Archiving unpins; pinning unarchives.

use super::ChatPresence;
use super::tools::{corrupt, signed_in};
use crate::AppCore;
use aai_comms::LastMessage;
use aai_core::CoreResult;
use aai_core::id::EmployeeId;
use aai_security::Actor;
use aai_storage::{StorageError, parse_ts, sqlx, ts};
use chrono::{DateTime, Utc};
use std::collections::HashMap;

impl AppCore {
    /// Archive or bring back the conversation with an employee, for `actor`
    /// only. Archiving twice moves the archive to now.
    pub async fn team_chat_set_archived(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        archived: bool,
    ) -> CoreResult<()> {
        self.chat_employee(actor, employee).await?;
        let user = signed_in(actor)?;
        if archived {
            let mut tx = self.db.pool().begin().await.map_err(StorageError::from)?;
            let employee = employee.to_string();
            // Out of the list and pinned to its top cannot both hold.
            sqlx::query("DELETE FROM chat_pins WHERE user_id = ? AND employee_id = ?")
                .bind(&user)
                .bind(&employee)
                .execute(&mut *tx)
                .await
                .map_err(StorageError::from)?;
            sqlx::query(
                "INSERT INTO chat_archive (user_id, employee_id, archived_at) VALUES (?, ?, ?)
                 ON CONFLICT (user_id, employee_id) DO UPDATE SET archived_at = excluded.archived_at",
            )
            .bind(&user)
            .bind(&employee)
            .bind(ts(Utc::now()))
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
            tx.commit().await.map_err(StorageError::from)?;
            Ok(())
        } else {
            self.chat_unarchive(&user, employee).await
        }
    }

    /// Take a conversation of the signed-in `user` out of the archive.
    pub(super) async fn chat_unarchive(&self, user: &str, employee: EmployeeId) -> CoreResult<()> {
        sqlx::query("DELETE FROM chat_archive WHERE user_id = ? AND employee_id = ?")
            .bind(user)
            .bind(employee.to_string())
            .execute(self.db.pool())
            .await
            .map_err(StorageError::from)?;
        Ok(())
    }

    /// When `actor` archived each conversation they archived. Rows of
    /// companies they may not message are harmless here: the list asks only
    /// for the employees it shows.
    pub(super) async fn chat_archived_at(
        &self,
        actor: &Actor,
    ) -> CoreResult<HashMap<EmployeeId, DateTime<Utc>>> {
        let user = signed_in(actor)?;
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT employee_id, archived_at FROM chat_archive WHERE user_id = ?")
                .bind(&user)
                .fetch_all(self.db.pool())
                .await
                .map_err(StorageError::from)?;
        rows.into_iter()
            .map(|(employee, at)| Ok((employee.parse().map_err(corrupt)?, parse_ts(&at)?)))
            .collect()
    }
}

/// Whether a conversation archived at `at` is still out of the list.
pub(super) fn stays_archived(
    at: Option<DateTime<Utc>>,
    last: Option<&LastMessage>,
    presence: ChatPresence,
) -> bool {
    let Some(at) = at else { return false };
    presence != ChatPresence::WaitingForYou && last.is_none_or(|m| m.created_at <= at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_comms::{MessageKind, Participant};
    use aai_core::id::MessageId;
    use chrono::Duration;

    fn last(at: DateTime<Utc>) -> LastMessage {
        LastMessage {
            id: MessageId::new(),
            author: Participant::Owner,
            kind: MessageKind::Chat,
            preview: "hi".into(),
            created_at: at,
        }
    }

    #[test]
    fn something_newer_or_waiting_brings_a_conversation_back() {
        let at = Utc::now();
        let idle = ChatPresence::Idle;
        assert!(!stays_archived(None, None, idle));
        assert!(stays_archived(Some(at), None, idle));
        assert!(stays_archived(Some(at), Some(&last(at)), idle));
        assert!(stays_archived(
            Some(at),
            Some(&last(at - Duration::hours(1))),
            ChatPresence::Working
        ));
        assert!(!stays_archived(
            Some(at),
            Some(&last(at + Duration::seconds(1))),
            idle
        ));
        assert!(!stays_archived(Some(at), None, ChatPresence::WaitingForYou));
    }
}
