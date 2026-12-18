//! Logging for unpaired senders, through the limits in [`crate::strangers`].

use super::OwnerLink;
use crate::error::LinkResult;
use crate::strangers::{LogSlot, SenderRate};
use crate::text;
use chrono::Duration;

/// How long events about unpaired senders are kept.
const STRANGER_EVENT_RETENTION_DAYS: i64 = 14;

impl OwnerLink {
    /// Count a message from an unpaired sender. Returns false when it must
    /// be dropped without being looked at (the sender is over its rate).
    pub(crate) async fn admit_stranger(&self, sender: &str) -> LinkResult<bool> {
        let rate = self.strangers().sender(sender, self.clock.now());
        match rate {
            SenderRate::Ok => Ok(true),
            SenderRate::JustLimited => {
                self.reject(
                    sender,
                    "too many messages from an unpaired sender; ignoring it for a minute",
                )
                .await?;
                Ok(false)
            }
            SenderRate::Limited => Ok(false),
        }
    }

    /// Silently ignore: nothing is sent back. The attempt is logged unless
    /// the per-minute cap on stranger events is reached.
    pub(crate) async fn reject(&self, sender: &str, why: &str) -> LinkResult<()> {
        let now = self.clock.now();
        let slot = self.strangers().log_slot(now);
        match slot {
            LogSlot::Ok { dropped: 0 } => {
                self.log("ownerlink.rejected_sender", Some(sender), None, why)
                    .await
            }
            LogSlot::Ok { dropped } => {
                let detail = format!("{why} ({dropped} earlier events were not logged)");
                self.log("ownerlink.rejected_sender", Some(sender), None, detail)
                    .await
            }
            LogSlot::JustCapped => {
                self.log(
                    "ownerlink.rejected_flood",
                    None,
                    None,
                    "many messages from unpaired senders; their events are counted, not logged, for the rest of this minute",
                )
                .await
            }
            LogSlot::Capped => {}
        }
        let prune = self.strangers().prune_due(now);
        if prune {
            let before = now - Duration::days(STRANGER_EVENT_RETENTION_DAYS);
            if let Err(e) = self.store.prune_stranger_events(self.kind, before).await {
                tracing::warn!(error = %e, "owner link could not prune old stranger events");
            }
        }
        Ok(())
    }

    /// Too many wrong codes: the code is gone. Tell the owner at the desk
    /// (event, audit, status) and on the paired phone if there is one.
    pub(crate) async fn pairing_burnt(&self, phone_paired: bool) -> LinkResult<()> {
        let now = self.clock.now();
        self.strangers().burnt(now);
        self.log(
            "ownerlink.pairing_burnt",
            None,
            None,
            "too many wrong codes; the pairing code was cancelled. Start pairing again at the desk",
        )
        .await;
        if phone_paired {
            self.store
                .enqueue(
                    self.kind,
                    "pairing_burnt",
                    text::PAIRING_BURNT_TEXT,
                    None,
                    None,
                    false,
                    now,
                )
                .await?;
            self.wake();
        }
        Ok(())
    }
}
