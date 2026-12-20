//! Offering held approvals again after a restart.
//!
//! The app's notice feeder only tells the phone about approvals that appear
//! while it runs. Approvals that were already held when the app started are
//! handed here once, by the app, when it is unlocked and outside quiet hours.
//! Nothing is sent twice: an approval that still has a queued message or
//! live (unused, unexpired) buttons on the phone is left alone. A queued
//! message goes out through the normal outbox, under the same rate limit.

use super::OwnerLink;
use crate::error::LinkResult;
use crate::model::{ApprovalNotice, Notice};

/// What [`OwnerLink::resend_approval`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resend {
    /// Queued for the phone, with fresh buttons at send time.
    Queued,
    /// The phone already has live buttons for it, or a message is queued.
    AlreadyOnPhone,
    /// Paused or in error: try again later, the owner may resume.
    NotNow,
    /// The link is off or no phone is paired: there is nobody to tell.
    NoPhone,
}

impl OwnerLink {
    /// Offer a still-held approval to the paired phone again, at most once
    /// per live message. The caller decides when (unlocked, not quiet).
    pub async fn resend_approval(&self, approval: &ApprovalNotice) -> LinkResult<Resend> {
        let Some(row) = self.row().await? else {
            return Ok(Resend::NoPhone);
        };
        if !row.enabled || !row.is_paired() {
            return Ok(Resend::NoPhone);
        }
        if row.paused || row.last_error.is_some() {
            return Ok(Resend::NotNow);
        }
        let now = self.clock.now();
        if self
            .store
            .approval_on_phone(self.kind, &approval.approval_id, now)
            .await?
        {
            return Ok(Resend::AlreadyOnPhone);
        }
        if !self.notify(&Notice::Approval(approval.clone())).await? {
            return Ok(Resend::NotNow);
        }
        self.log(
            "ownerlink.resent",
            None,
            Some(&approval.approval_id),
            "held when the app started; offered to the phone again",
        )
        .await;
        Ok(Resend::Queued)
    }
}
