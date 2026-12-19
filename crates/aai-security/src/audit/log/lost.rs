//! Entries that could not be written, and the gap markers that account for them.

use super::*;

/// An entry that could not be written to the trail.
#[derive(Debug, Clone, Serialize)]
pub struct LostEntry {
    pub action: String,
    pub resource_kind: String,
    pub resource_id: Option<String>,
    /// When the write was given up.
    pub at: String,
    /// Why it failed.
    pub error: String,
}

impl AuditLog {
    pub(super) fn lost_list(&self) -> std::sync::MutexGuard<'_, Vec<LostEntry>> {
        // A panic while holding this lock cannot leave the list inconsistent.
        self.lost.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Remember that `entry` could not be written because of `error`.
    ///
    /// Logged at error level. A `audit.records_lost` marker naming it is
    /// written ahead of the next entry appended (or by [`Self::flush_lost`]),
    /// so the gap is part of the chain and counted by [`Self::verify_chain`].
    /// For callers that have nobody to return the error to, such as the event
    /// recorder; everyone else should propagate the error from
    /// [`Self::record`] instead.
    pub fn note_lost(&self, entry: &AuditEntry, error: &SecurityError) {
        tracing::error!(
            action = %entry.action,
            resource_kind = %entry.resource_kind,
            error = %error,
            "an audit entry could not be written; a gap marker will record it"
        );
        self.lost_list().push(LostEntry {
            action: cut(&redact(&entry.action), 200),
            resource_kind: cut(&redact(&entry.resource_kind), 200),
            resource_id: entry.resource_id.as_deref().map(|r| cut(&redact(r), 500)),
            at: ts(self.clock.now()),
            error: cut(&redact(&error.to_string()), 500),
        });
    }

    /// Lost entries not yet accounted for by a marker in the trail.
    pub fn unmarked_lost(&self) -> usize {
        self.lost_list().len()
    }

    /// Write the `audit.records_lost` marker for entries passed to
    /// [`Self::note_lost`] now, without waiting for the next append. Returns
    /// how many lost entries the marker accounts for (0: nothing pending).
    pub async fn flush_lost(&self) -> SecurityResult<usize> {
        if self.unmarked_lost() == 0 {
            return Ok(0);
        }
        let key = self.key().await?;
        let mut last_known = self.append.lock().await;
        if last_known.is_none() {
            *last_known = self.read_anchor().await?;
        }
        let (written, flushed) = self.append_retrying(&mut last_known, &key, None).await?;
        if let Some(last) = written.last() {
            self.advance_anchor(&mut last_known, last).await?;
        }
        Ok(flushed)
    }
}
