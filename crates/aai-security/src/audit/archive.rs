//! Retention by sealed archive segments.
//!
//! Audit rows are never deleted silently. To shorten the table:
//!
//! 1. [`AuditLog::seal_segment`] exports the oldest unsealed rows as one JSON
//!    document and stores a checkpoint (range, boundary hashes, SHA-256 of the
//!    export, MAC). Nothing is deleted yet.
//! 2. The caller writes the export to durable storage.
//! 3. [`AuditLog::prune_segment`] deletes the rows, and only if the caller
//!    presents the export's SHA-256 (proof it actually has the document). The
//!    database trigger allows a delete only for rows covered by a checkpoint.
//!
//! The chain continues across the gap: verification starts from the
//! checkpoint's `last_hash`. An exported segment can be checked at any later
//! time with [`verify_segment_export`].

use super::chain::{self, RawRow, SegmentFields};
use super::log::{AuditLog, ROW_COLS, SegmentRow, raw_from_row};
use crate::actor::{ActorKind, ActorRef};
use crate::crypto::{ct_eq, hex, sha256};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::SegmentId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Format tag of an exported segment document.
pub const SEGMENT_FORMAT: &str = "aai-audit-segment-v1";
/// Most rows one segment may hold (keeps one export in memory-friendly size).
pub const SEGMENT_MAX_ROWS: i64 = 250_000;

/// The checkpoint of a sealed segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SegmentInfo {
    pub id: SegmentId,
    pub first_seq: i64,
    pub last_seq: i64,
    pub entry_count: i64,
    /// `prev_hash` of the first row of the segment.
    pub first_prev_hash: String,
    /// Hash of the last row: where the chain continues.
    pub last_hash: String,
    /// SHA-256 (hex) of the exported document.
    pub export_sha256: String,
    pub sealed_at: DateTime<Utc>,
    pub sealed_by: ActorRef,
    /// Whether the rows have been removed from the table.
    pub pruned: bool,
}

/// A freshly sealed segment: the checkpoint and the document to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSegment {
    pub info: SegmentInfo,
    /// The export. Write these exact bytes to the archive; their SHA-256 is
    /// `info.export_sha256`.
    pub export_json: String,
}

/// The exported document. Rows are stored exactly as in the database so the
/// chain can be re-verified from the file alone.
#[derive(Debug, Serialize, Deserialize)]
struct SegmentDocument {
    format: String,
    segment_id: String,
    first_seq: i64,
    last_seq: i64,
    first_prev_hash: String,
    last_hash: String,
    rows: Vec<RawRow>,
}

fn info_from_row(s: &SegmentRow, pruned: bool) -> SecurityResult<SegmentInfo> {
    let kind = ActorKind::parse(&s.sealed_by_kind).ok_or_else(|| {
        StorageError::Corrupt(format!("segment actor kind {:?}", s.sealed_by_kind))
    })?;
    Ok(SegmentInfo {
        id: s
            .id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("segment id {:?}", s.id)))?,
        first_seq: s.first_seq,
        last_seq: s.last_seq,
        entry_count: s.entry_count,
        first_prev_hash: s.first_prev_hash.clone(),
        last_hash: s.last_hash.clone(),
        export_sha256: s.export_sha256.clone(),
        sealed_at: parse_ts(&s.sealed_at)?,
        sealed_by: ActorRef::from_stored(kind, s.sealed_by_id.clone(), None),
        pruned,
    })
}

/// Check the internal chain of `rows` starting from `first_prev_hash`.
/// Returns the hash of the last row.
fn verify_rows(rows: &[RawRow], first_seq: i64, first_prev_hash: &str) -> SecurityResult<String> {
    let mut prev = first_prev_hash.to_string();
    for (seq, r) in (first_seq..).zip(rows) {
        if r.seq != seq {
            return Err(SecurityError::AuditIntegrity(format!(
                "expected row {seq}, found {}",
                r.seq
            )));
        }
        if r.prev_hash != prev {
            return Err(SecurityError::AuditIntegrity(format!(
                "row {seq} does not link to the row before it"
            )));
        }
        if r.compute_hash() != r.hash {
            return Err(SecurityError::AuditIntegrity(format!(
                "row {seq} does not match its hash"
            )));
        }
        prev = r.hash.clone();
    }
    Ok(prev)
}

/// Verify an exported segment document against its checkpoint: the bytes are
/// the ones that were sealed (SHA-256), and the rows inside form an intact
/// chain between the checkpoint's boundary hashes. Returns the row count.
///
/// This needs no key: the checkpoint row (which is MACed and verified by
/// [`AuditLog::verify_chain`]) vouches for the document's digest.
pub fn verify_segment_export(export_json: &str, checkpoint: &SegmentInfo) -> SecurityResult<u64> {
    let digest = hex(&sha256(&[export_json.as_bytes()]));
    if !ct_eq(digest.as_bytes(), checkpoint.export_sha256.as_bytes()) {
        return Err(SecurityError::AuditIntegrity(
            "the document is not the one that was sealed (SHA-256 differs)".into(),
        ));
    }
    let doc: SegmentDocument = serde_json::from_str(export_json)?;
    if doc.format != SEGMENT_FORMAT
        || doc.segment_id != checkpoint.id.to_string()
        || doc.first_seq != checkpoint.first_seq
        || doc.last_seq != checkpoint.last_seq
        || doc.rows.len() as i64 != checkpoint.entry_count
    {
        return Err(SecurityError::AuditIntegrity(
            "the document does not describe this segment".into(),
        ));
    }
    let last = verify_rows(&doc.rows, checkpoint.first_seq, &checkpoint.first_prev_hash)?;
    if last != checkpoint.last_hash {
        return Err(SecurityError::AuditIntegrity(
            "the document's last row is not the sealed last row".into(),
        ));
    }
    Ok(doc.rows.len() as u64)
}

impl AuditLog {
    /// Sealed segments, oldest first.
    pub async fn list_segments(&self) -> SecurityResult<Vec<SegmentInfo>> {
        let mut out = Vec::new();
        for s in self.segments().await? {
            let (n,): (i64,) =
                sqlx::query_as("SELECT COUNT(*) FROM security_audit WHERE seq BETWEEN ? AND ?")
                    .bind(s.first_seq)
                    .bind(s.last_seq)
                    .fetch_one(&self.pool)
                    .await?;
            out.push(info_from_row(&s, n == 0)?);
        }
        Ok(out)
    }

    /// Seal every unsealed row up to and including `through_seq` into one
    /// segment. Nothing is deleted. The newest row can never be sealed away:
    /// at least one row stays in the table so the chain head remains visible.
    ///
    /// Authorisation is the caller's job (`SecurityService::seal_audit_segment`).
    pub async fn seal_segment(
        &self,
        through_seq: i64,
        sealed_by: &ActorRef,
    ) -> SecurityResult<SealedSegment> {
        let key = self.key().await?;
        let _guard = self.append.lock().await;
        let segments = self.segments().await?;
        let first_seq = segments.last().map_or(1, |s| s.last_seq + 1);
        let first_prev_hash = segments
            .last()
            .map_or(chain::GENESIS_HASH.to_string(), |s| s.last_hash.clone());
        let (max_seq,): (Option<i64>,) = sqlx::query_as("SELECT MAX(seq) FROM security_audit")
            .fetch_one(&self.pool)
            .await?;
        let max_seq = max_seq.unwrap_or(0);
        if through_seq < first_seq {
            return Err(SecurityError::Invalid(format!(
                "rows up to {through_seq} are already sealed; the next segment starts at {first_seq}"
            )));
        }
        if through_seq >= max_seq {
            return Err(SecurityError::Invalid(format!(
                "the newest row ({max_seq}) cannot be sealed; choose a sequence number below it"
            )));
        }
        if through_seq - first_seq + 1 > SEGMENT_MAX_ROWS {
            return Err(SecurityError::Invalid(format!(
                "a segment holds at most {SEGMENT_MAX_ROWS} rows; seal in several steps"
            )));
        }
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ROW_COLS} FROM security_audit WHERE seq BETWEEN ? AND ? ORDER BY seq"
        )))
        .bind(first_seq)
        .bind(through_seq)
        .fetch_all(&self.pool)
        .await?;
        let rows: Vec<RawRow> = rows.iter().map(raw_from_row).collect::<Result<_, _>>()?;
        if rows.len() as i64 != through_seq - first_seq + 1 {
            return Err(SecurityError::AuditIntegrity(format!(
                "rows {first_seq}..={through_seq} are not all present; run verify_chain"
            )));
        }
        // Refuse to put a seal on a damaged range.
        let last_hash = verify_rows(&rows, first_seq, &first_prev_hash)?;
        for r in &rows {
            let mac = chain::row_mac(key.bytes.expose(), &r.hash)?;
            if r.key_id != key.id || !ct_eq(mac.as_bytes(), r.mac.as_bytes()) {
                return Err(SecurityError::AuditIntegrity(format!(
                    "row {} fails its MAC; run verify_chain",
                    r.seq
                )));
            }
        }
        let id = SegmentId::new();
        let entry_count = rows.len() as i64;
        let doc = SegmentDocument {
            format: SEGMENT_FORMAT.to_string(),
            segment_id: id.to_string(),
            first_seq,
            last_seq: through_seq,
            first_prev_hash: first_prev_hash.clone(),
            last_hash: last_hash.clone(),
            rows,
        };
        let export_json = serde_json::to_string(&doc)?;
        let export_sha256 = hex(&sha256(&[export_json.as_bytes()]));
        let sealed_at = self.clock.now();
        let row = SegmentRow {
            id: id.to_string(),
            first_seq,
            last_seq: through_seq,
            entry_count,
            first_prev_hash,
            last_hash,
            export_sha256,
            sealed_at: ts(sealed_at),
            sealed_by_kind: sealed_by.kind().as_str().to_string(),
            sealed_by_id: sealed_by.id().map(str::to_string),
            key_id: key.id.clone(),
            mac: String::new(),
        };
        let fields: SegmentFields<'_> = row.fields();
        let mac = chain::segment_mac(key.bytes.expose(), &fields)?;
        sqlx::query(
            "INSERT INTO security_audit_segments (id, first_seq, last_seq, entry_count, first_prev_hash, last_hash, export_sha256,
                                                  sealed_at, sealed_by_kind, sealed_by_id, key_id, mac)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&row.id)
        .bind(row.first_seq)
        .bind(row.last_seq)
        .bind(row.entry_count)
        .bind(&row.first_prev_hash)
        .bind(&row.last_hash)
        .bind(&row.export_sha256)
        .bind(&row.sealed_at)
        .bind(&row.sealed_by_kind)
        .bind(&row.sealed_by_id)
        .bind(&row.key_id)
        .bind(&mac)
        .execute(&self.pool)
        .await?;
        Ok(SealedSegment {
            info: info_from_row(&row, false)?,
            export_json,
        })
    }

    /// Delete the rows of a sealed segment. `export_sha256` must be the
    /// SHA-256 of the export the caller stored. Returns how many rows were removed.
    pub async fn prune_segment(&self, id: SegmentId, export_sha256: &str) -> SecurityResult<u64> {
        let _guard = self.append.lock().await;
        let segments = self.segments().await?;
        let seg = segments
            .iter()
            .find(|s| s.id == id.to_string())
            .ok_or_else(|| SecurityError::not_found("audit segment", id))?;
        if !ct_eq(
            seg.export_sha256.as_bytes(),
            export_sha256.trim().to_ascii_lowercase().as_bytes(),
        ) {
            return Err(SecurityError::Invalid(
                "the SHA-256 does not match the sealed export; store the export first and pass the digest of the stored file".into(),
            ));
        }
        let n = sqlx::query("DELETE FROM security_audit WHERE seq BETWEEN ? AND ?")
            .bind(seg.first_seq)
            .bind(seg.last_seq)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n)
    }
}
