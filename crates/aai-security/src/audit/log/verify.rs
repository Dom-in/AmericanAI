//! Walking the trail and reporting the first broken link.

use super::*;

/// What kind of damage verification found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakKind {
    /// The row's content does not match its hash: it was edited.
    HashMismatch,
    /// The row does not point at the row before it: a row was removed,
    /// inserted or moved.
    PrevLinkMismatch,
    /// Sequence numbers are not consecutive: rows are missing.
    SeqGap,
    /// The hash is consistent but the MAC is not: the chain was recomputed
    /// by someone who does not hold the key.
    MacMismatch,
    /// The row was signed with a key this installation no longer has.
    UnknownKey,
    /// The newest rows are gone: the anchor outside the database points past
    /// the end of the table.
    Truncated,
    /// The row the anchor points at has a different hash.
    AnchorMismatch,
    /// Rows are missing at the start and no sealed segment accounts for them.
    MissingStart,
    /// A sealed-segment checkpoint is inconsistent or fails its MAC.
    SegmentInvalid,
    /// A row holds a value the app never writes there, so it was edited.
    Unreadable,
}

/// The first broken link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainBreak {
    /// The sequence number at which the problem shows.
    pub seq: i64,
    pub kind: BreakKind,
    pub detail: String,
}

/// How the anchor in the key store relates to the newest row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorStatus {
    /// Anchor and newest row agree.
    Current,
    /// The anchor is this many rows behind (the app stopped between writing
    /// a row and updating the anchor). The rows after it are still covered by
    /// the MAC, but their truncation would not have been noticed.
    Behind(i64),
    /// No anchor is stored although rows exist. Truncation cannot be ruled out.
    Missing,
    /// No rows and no anchor: a new installation.
    Empty,
}

/// Result of [`AuditLog::verify_chain`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainReport {
    /// True when no break was found.
    pub ok: bool,
    /// Rows whose hash, link and MAC were checked.
    pub entries_checked: u64,
    /// Sealed-segment checkpoints checked.
    pub segments_checked: u64,
    /// Sequence number of the newest row, if any (in the table or sealed).
    pub head_seq: Option<i64>,
    pub first_break: Option<ChainBreak>,
    pub anchor: AnchorStatus,
    /// How many `audit.tamper_detected` entries the trail contains: evidence
    /// of rows removed or replaced in the past, which the chain itself can no
    /// longer show. Does not affect `ok`.
    pub tamper_alerts: i64,
    /// How many `audit.records_lost` markers the trail contains: places where
    /// entries could not be written. Does not affect `ok` (the chain itself
    /// is intact), but the trail is incomplete there.
    pub recording_gaps: i64,
    /// How many entries were lost in total: those the markers account for
    /// plus those this process has not been able to mark yet.
    pub lost_entries: i64,
}

impl AuditLog {
    /// Walk the whole trail and report the first broken link.
    ///
    /// Checks, in order: the sealed-segment checkpoints (contiguous, MAC
    /// valid); that the first row present continues from genesis or from a
    /// checkpoint; every row's sequence number, link to its predecessor, hash
    /// and MAC; and finally the anchor kept outside the database, which is
    /// what reveals a truncated tail.
    ///
    /// Takes the append lock, so it sees a consistent trail. Cost is linear in
    /// the number of rows.
    pub async fn verify_chain(&self) -> SecurityResult<ChainReport> {
        let key = self.key().await?;
        let _guard = self.append.lock().await;
        self.verify_locked(&key).await
    }

    /// [`Self::verify_chain`] for a caller that holds the append lock.
    pub(super) async fn verify_locked(&self, key: &AuditKey) -> SecurityResult<ChainReport> {
        let mut report = ChainReport {
            ok: true,
            entries_checked: 0,
            segments_checked: 0,
            head_seq: None,
            first_break: None,
            anchor: AnchorStatus::Empty,
            tamper_alerts: 0,
            recording_gaps: 0,
            lost_entries: 0,
        };
        let (alerts,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM security_audit WHERE action = ?")
                .bind(TAMPER_ACTION)
                .fetch_one(&self.pool)
                .await?;
        report.tamper_alerts = alerts;
        let (gaps, lost): (i64, Option<i64>) = sqlx::query_as(
            "SELECT COUNT(*), SUM(COALESCE(json_extract(details, '$.lost'), 1)) FROM security_audit WHERE action = ?",
        )
        .bind(GAP_ACTION)
        .fetch_one(&self.pool)
        .await?;
        report.recording_gaps = gaps;
        report.lost_entries = lost.unwrap_or(0) + self.unmarked_lost() as i64;
        let fail = |mut report: ChainReport, seq: i64, kind: BreakKind, detail: String| {
            report.ok = false;
            report.first_break = Some(ChainBreak { seq, kind, detail });
            Ok(report)
        };

        // 1. Segment checkpoints.
        let segments = self.segments().await?;
        let mut expected_first = 1;
        let mut expected_prev = GENESIS_HASH.to_string();
        for s in &segments {
            if s.first_seq != expected_first
                || s.first_prev_hash != expected_prev
                || s.entry_count != s.last_seq - s.first_seq + 1
            {
                return fail(
                    report,
                    s.first_seq,
                    BreakKind::SegmentInvalid,
                    format!("segment {} does not continue the chain", s.id),
                );
            }
            if s.key_id != key.id {
                return fail(
                    report,
                    s.first_seq,
                    BreakKind::UnknownKey,
                    format!("segment {} was sealed with key {}", s.id, s.key_id),
                );
            }
            let mac = chain::segment_mac(key.bytes.expose(), &s.fields())?;
            if !ct_eq(mac.as_bytes(), s.mac.as_bytes()) {
                return fail(
                    report,
                    s.first_seq,
                    BreakKind::SegmentInvalid,
                    format!("segment {} fails its MAC", s.id),
                );
            }
            expected_first = s.last_seq + 1;
            expected_prev = s.last_hash.clone();
            report.segments_checked += 1;
            report.head_seq = Some(s.last_seq);
        }

        // 2. Where do the rows in the table start?
        let (min_seq,): (Option<i64>,) = sqlx::query_as("SELECT MIN(seq) FROM security_audit")
            .fetch_one(&self.pool)
            .await?;
        let mut hash_at: Option<(i64, String)> = None; // newest verified (seq, hash)
        if let Some(min_seq) = min_seq {
            let (mut expected_seq, mut prev) = if min_seq == 1 {
                (1, GENESIS_HASH.to_string())
            } else if let Some(s) = segments.iter().find(|s| s.last_seq == min_seq - 1) {
                (min_seq, s.last_hash.clone())
            } else if let Some(s) = segments.iter().find(|s| s.first_seq == min_seq) {
                // A sealed but not yet pruned segment starts here.
                (min_seq, s.first_prev_hash.clone())
            } else {
                return fail(
                    report,
                    min_seq,
                    BreakKind::MissingStart,
                    format!(
                        "the trail starts at {min_seq} and no sealed segment accounts for the rows before it"
                    ),
                );
            };

            // 3. Every row.
            loop {
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {ROW_COLS} FROM security_audit WHERE seq >= ? ORDER BY seq LIMIT 1000"
                )))
                .bind(expected_seq)
                .fetch_all(&self.pool)
                .await?;
                if rows.is_empty() {
                    break;
                }
                for r in &rows {
                    let raw = match raw_from_row(r) {
                        Ok(raw) => raw,
                        Err(e) => {
                            return fail(
                                report,
                                expected_seq,
                                BreakKind::Unreadable,
                                format!("the row could not be read: {e}"),
                            );
                        }
                    };
                    if raw.seq != expected_seq {
                        return fail(
                            report,
                            expected_seq,
                            BreakKind::SeqGap,
                            format!(
                                "expected row {expected_seq}, found {}: rows are missing",
                                raw.seq
                            ),
                        );
                    }
                    if raw.prev_hash != prev {
                        return fail(
                            report,
                            raw.seq,
                            BreakKind::PrevLinkMismatch,
                            "the row does not link to the row before it".to_string(),
                        );
                    }
                    if raw.compute_hash() != raw.hash {
                        return fail(
                            report,
                            raw.seq,
                            BreakKind::HashMismatch,
                            "the row's content does not match its hash".to_string(),
                        );
                    }
                    if raw.key_id != key.id {
                        return fail(
                            report,
                            raw.seq,
                            BreakKind::UnknownKey,
                            format!("the row was signed with key {}", raw.key_id),
                        );
                    }
                    let mac = chain::row_mac(key.bytes.expose(), &raw.hash)?;
                    if !ct_eq(mac.as_bytes(), raw.mac.as_bytes()) {
                        return fail(
                            report,
                            raw.seq,
                            BreakKind::MacMismatch,
                            "the row's MAC is not valid for its hash".to_string(),
                        );
                    }
                    prev = raw.hash.clone();
                    hash_at = Some((raw.seq, raw.hash));
                    expected_seq += 1;
                    report.entries_checked += 1;
                }
            }
            if let Some((seq, _)) = &hash_at {
                report.head_seq = Some(report.head_seq.map_or(*seq, |h| h.max(*seq)));
            }
        }

        // 4. The anchor outside the database.
        let head_seq = report.head_seq.unwrap_or(0);
        match self.read_anchor().await? {
            None => {
                report.anchor = if head_seq == 0 {
                    AnchorStatus::Empty
                } else {
                    AnchorStatus::Missing
                }
            }
            Some((anchor_seq, anchor_hash)) => {
                if anchor_seq > head_seq {
                    return fail(
                        report,
                        head_seq + 1,
                        BreakKind::Truncated,
                        format!(
                            "the anchor records row {anchor_seq} but the trail ends at {head_seq}: the newest rows were removed"
                        ),
                    );
                }
                let known: Option<String> =
                    if hash_at.as_ref().is_some_and(|(s, _)| *s == anchor_seq) {
                        hash_at.map(|(_, h)| h)
                    } else if let Some(s) = segments.iter().find(|s| s.last_seq == anchor_seq) {
                        Some(s.last_hash.clone())
                    } else {
                        let row: Option<(String,)> =
                            sqlx::query_as("SELECT hash FROM security_audit WHERE seq = ?")
                                .bind(anchor_seq)
                                .fetch_optional(&self.pool)
                                .await?;
                        row.map(|r| r.0)
                    };
                // `None`: the anchored row sits inside a pruned segment; its
                // checkpoint was verified above, there is nothing to compare.
                if let Some(hash) = known
                    && !ct_eq(hash.as_bytes(), anchor_hash.as_bytes())
                {
                    return fail(
                        report,
                        anchor_seq,
                        BreakKind::AnchorMismatch,
                        "the row the anchor points at was replaced".to_string(),
                    );
                }
                report.anchor = if anchor_seq == head_seq {
                    AnchorStatus::Current
                } else {
                    AnchorStatus::Behind(head_seq - anchor_seq)
                };
            }
        }
        Ok(report)
    }

    /// Number of rows currently in the table (sealed and pruned rows excluded).
    pub async fn len(&self) -> SecurityResult<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_audit")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    pub async fn is_empty(&self) -> SecurityResult<bool> {
        Ok(self.len().await? == 0)
    }
}
