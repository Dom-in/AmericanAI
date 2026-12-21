//! Going on with the shorter trail that a restored backup brought along.

use super::*;

impl AuditLog {
    /// Write `entry` as the first one after a restore, without the tamper
    /// alert that entries missing from the end would otherwise cause.
    ///
    /// The anchor outside the database still points at entries the restore
    /// removed. The caller vouches that a restore the owner asked for was just
    /// applied; everything else is checked here. Returns `None` and writes
    /// nothing, so that the next entry raises the alert as always, unless
    ///
    /// * this process has not written to the trail yet, and
    /// * the whole trail verifies and only its end differs from the anchor.
    ///
    /// The entry's details are extended with the anchored and the found end,
    /// so the trail itself says what is missing from it.
    pub async fn record_after_restore(
        &self,
        mut entry: AuditEntry,
    ) -> SecurityResult<Option<AuditRecord>> {
        let key = self.key().await?;
        let mut last_known = self.append.lock().await;
        if last_known.is_some() {
            return Ok(None);
        }
        let report = self.verify_locked(&key).await?;
        let ends_elsewhere = report.first_break.as_ref().is_some_and(|b| {
            // Both are found last, after every row has been verified.
            matches!(b.kind, BreakKind::Truncated | BreakKind::AnchorMismatch)
        });
        let (true, Some((anchor_seq, _))) = (ends_elsewhere, self.read_anchor().await?) else {
            return Ok(None);
        };
        let head = self.head(&mut *self.pool.acquire().await?).await?;
        if let Some(details) = entry.details.as_object_mut() {
            details.insert("expected_head_seq".into(), anchor_seq.into());
            details.insert("found_head_seq".into(), head.0.into());
        }
        // Compared again inside the transaction that writes the entry. If that
        // fails the anchor has not moved, and the next entry raises the alert.
        let mut verified_end = (head.0 > 0).then_some(head);
        let (mut written, _) = self
            .append_retrying(&mut verified_end, &key, Some(&entry))
            .await?;
        let raw = written
            .pop()
            .ok_or_else(|| SecurityError::Internal("audit append wrote no row".into()))?;
        self.advance_anchor(&mut last_known, &raw).await?;
        record_from_raw(raw).map(Some)
    }
}
