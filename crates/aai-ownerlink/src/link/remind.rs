//! Reminding the phone of approvals that still wait for the owner.
//!
//! The buttons on an approval message run out after a while, so an approval
//! nobody answered would leave the phone with dead buttons. After the number
//! of hours the owner chose, and again every as many hours while it still
//! waits, the app may hand the approval here and the phone gets a message
//! that says how long it has waited, with fresh buttons.
//!
//! A reminder decides nothing. An approval that is never answered is never
//! approved, denied or closed; it keeps waiting.
//!
//! When the phone was last told is read from the database, so a restart
//! neither repeats a reminder nor restarts the wait.

use super::OwnerLink;
use crate::error::LinkResult;
use crate::model::{ApprovalNotice, Notice};
use chrono::{DateTime, Duration, Utc};

/// What [`OwnerLink::remind_approval`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reminder {
    /// Queued for the phone, with fresh buttons at send time.
    Queued,
    /// It has not waited long enough, or the phone was told about it (or
    /// still has live buttons for it) within the interval.
    NotDue,
    /// Paused or in error: try again later, the owner may resume.
    NotNow,
    /// The link is off or no phone is paired: there is nobody to tell.
    NoPhone,
}

impl OwnerLink {
    /// Remind the paired phone of a still-held approval that has waited
    /// since `since`, if `after` has passed since then and since the phone was
    /// last told. The caller passes only approvals that
    /// are still held, and decides when (unlocked, not quiet).
    pub async fn remind_approval(
        &self,
        approval: &ApprovalNotice,
        since: DateTime<Utc>,
        after: Duration,
    ) -> LinkResult<Reminder> {
        let Some(row) = self.row().await? else {
            return Ok(Reminder::NoPhone);
        };
        if !row.enabled || !row.is_paired() {
            return Ok(Reminder::NoPhone);
        }
        if row.paused || row.last_error.is_some() {
            return Ok(Reminder::NotNow);
        }
        let now = self.clock.now();
        let waited = now - since;
        if waited < after {
            return Ok(Reminder::NotDue);
        }
        let id = &approval.approval_id;
        let told = self.store.last_told(self.kind, id).await?;
        if told.is_some_and(|t| now - t < after)
            || self.store.approval_on_phone(self.kind, id, now).await?
        {
            return Ok(Reminder::NotDue);
        }
        let waited_hours = waited.num_hours();
        let notice = Notice::Reminder {
            approval: approval.clone(),
            waited_hours,
        };
        if !self.notify(&notice).await? {
            return Ok(Reminder::NotNow);
        }
        self.log(
            "ownerlink.reminded",
            None,
            Some(id),
            format!("still waiting after {waited_hours} h; reminder queued for the phone"),
        )
        .await;
        Ok(Reminder::Queued)
    }
}
