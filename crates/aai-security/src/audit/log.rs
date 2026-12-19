//! Appending to and verifying the audit trail.

use super::chain::{self, GENESIS_HASH, RawRow, SegmentFields};
use super::{AuditEntry, AuditOutcome, AuditRecord, parse_risk, risk_str};
use crate::actor::{ActorKind, ActorRef};
use crate::clock::Clock;
use crate::crypto::{ct_eq, hex, random_bytes, unhex};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::AuditId;
use crate::keys::{AUDIT_ANCHOR_NAME, AUDIT_KEY_NAME, KeyProvider};
use crate::redact::{redact, redact_json};
use crate::secret::Secret;
use aai_storage::{StorageError, parse_ts, ts};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell};

mod keys;
mod lost;
mod rows;
mod verify;

pub use lost::LostEntry;
pub(crate) use rows::{SegmentRow, raw_from_row, record_from_raw};
pub use verify::{AnchorStatus, BreakKind, ChainBreak, ChainReport};

/// Action name of the entry written when tampering is noticed at append time.
pub const TAMPER_ACTION: &str = "audit.tamper_detected";
/// Action name of the entry that records audit entries which could not be
/// written (see [`AuditLog::note_lost`]). Its details say how many and which.
pub const GAP_ACTION: &str = "audit.records_lost";
/// How often an append is attempted when SQLite reports the database busy.
const BUSY_ATTEMPTS: u32 = 6;
/// Pause before the first retry; doubled for each further one.
const BUSY_BACKOFF_MS: u64 = 25;
/// Most lost entries described one by one in a gap marker; the count is
/// always exact.
const MAX_LOST_LISTED: usize = 50;
/// Longest `reason` stored, in characters. Longer text is cut (and marked).
const MAX_REASON_CHARS: usize = 2000;
/// Largest `details` document stored, in bytes of JSON. Larger documents are
/// replaced by a note; the audit trail is not a blob store.
const MAX_DETAILS_BYTES: usize = 64 * 1024;

pub(crate) const ROW_COLS: &str = "seq, id, at, actor_kind, actor_id, session_id, action, resource_kind, resource_id, outcome, risk, \
                                   reason, company_id, task_id, run_id, details, prev_hash, hash, key_id, mac";

pub(crate) struct AuditKey {
    pub bytes: Secret<Vec<u8>>,
    pub id: String,
}

/// The audit trail. Cheap to clone; clones share the append lock.
#[derive(Clone)]
pub struct AuditLog {
    pub(crate) pool: SqlitePool,
    pub(crate) keys: Arc<dyn KeyProvider>,
    pub(crate) clock: Arc<dyn Clock>,
    /// Serialises appends (each row needs the hash of the one before it) and
    /// remembers the last row this process wrote, or the anchor before that.
    pub(crate) append: Arc<Mutex<Option<(i64, String)>>>,
    key: Arc<OnceCell<Arc<AuditKey>>>,
    /// Entries that could not be written and are not yet accounted for by a
    /// gap marker in the trail. Written out ahead of the next append.
    lost: Arc<std::sync::Mutex<Vec<LostEntry>>>,
}

/// Whether an error is SQLite reporting the database busy or locked
/// (`SQLITE_BUSY`, `SQLITE_LOCKED` and their extended codes, such as
/// `SQLITE_BUSY_SNAPSHOT` = 517): worth retrying.
fn is_busy(e: &SecurityError) -> bool {
    match e {
        SecurityError::Storage(StorageError::Sqlx(sqlx::Error::Database(d))) => d
            .code()
            .and_then(|c| c.parse::<i32>().ok())
            .is_some_and(|c| matches!(c & 0xff, 5 | 6)),
        _ => false,
    }
}

fn cut(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str(" [truncated]");
    out
}

impl AuditLog {
    pub fn new(pool: SqlitePool, keys: Arc<dyn KeyProvider>, clock: Arc<dyn Clock>) -> Self {
        Self {
            pool,
            keys,
            clock,
            append: Arc::new(Mutex::new(None)),
            key: Arc::new(OnceCell::new()),
            lost: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    /// Append one entry. Returns the stored row.
    ///
    /// `reason` and `details` are redacted first. The row is committed before
    /// the anchor in the key store is advanced; if the anchor update fails the
    /// error is returned (the row stays, and verification reports the anchor
    /// as behind).
    ///
    /// Before appending, the end of the table is compared with the anchor (on
    /// the first append after start) or with the last row this process wrote
    /// (afterwards). If rows were removed or replaced in between, an
    /// `audit.tamper_detected` entry is written first, so the evidence is part
    /// of the chain even though the removed rows are gone. Likewise an
    /// `audit.records_lost` marker for entries passed to [`Self::note_lost`].
    ///
    /// The append runs in a `BEGIN IMMEDIATE` transaction and is retried with
    /// backoff while the database is busy. If it still fails, the error is
    /// returned and nothing was written.
    pub async fn record(&self, entry: AuditEntry) -> SecurityResult<AuditRecord> {
        let key = self.key().await?;
        let mut last_known = self.append.lock().await;
        if last_known.is_none() {
            *last_known = self.read_anchor().await?;
        }
        let (mut written, _) = self
            .append_retrying(&mut last_known, &key, Some(&entry))
            .await?;
        let raw = written
            .pop()
            .ok_or_else(|| SecurityError::Internal("audit append wrote no row".into()))?;
        self.advance_anchor(&mut last_known, &raw).await?;
        record_from_raw(raw)
    }

    /// Remember the new end of the chain and move the anchor there.
    async fn advance_anchor(
        &self,
        last_known: &mut Option<(i64, String)>,
        raw: &RawRow,
    ) -> SecurityResult<()> {
        *last_known = Some((raw.seq, raw.hash.clone()));
        self.provider_set(
            AUDIT_ANCHOR_NAME,
            Secret::new(format!("{}:{}", raw.seq, raw.hash)),
        )
        .await
    }

    /// [`Self::append_once`], retried with exponential backoff while SQLite
    /// reports the database busy. Any other error, or still busy after
    /// [`BUSY_ATTEMPTS`], is returned: the caller decides what a missing
    /// entry means, nothing is dropped silently here.
    async fn append_retrying(
        &self,
        last_known: &mut Option<(i64, String)>,
        key: &AuditKey,
        entry: Option<&AuditEntry>,
    ) -> SecurityResult<(Vec<RawRow>, usize)> {
        let mut attempt = 1;
        loop {
            match self.append_once(last_known, key, entry).await {
                Ok(done) => return Ok(done),
                Err(e) if is_busy(&e) && attempt < BUSY_ATTEMPTS => {
                    let pause = BUSY_BACKOFF_MS << (attempt - 1);
                    tracing::warn!(attempt, pause_ms = pause, error = %e, "audit append found the database busy; retrying");
                    tokio::time::sleep(std::time::Duration::from_millis(pause)).await;
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// One attempt at extending the chain, in a single `BEGIN IMMEDIATE`
    /// transaction: the write lock is taken before the head is read, so no
    /// other connection can commit in between (with WAL, a deferred
    /// transaction that reads and then writes fails with
    /// `SQLITE_BUSY_SNAPSHOT` if anyone committed meanwhile, and
    /// `busy_timeout` does not help with that).
    ///
    /// Writes, in order: a tamper alert if needed, a gap marker for entries
    /// noted as lost, then `entry` if given. Returns the rows written and how
    /// many lost entries the gap marker covered (those are then forgotten).
    async fn append_once(
        &self,
        last_known: &Option<(i64, String)>,
        key: &AuditKey,
        entry: Option<&AuditEntry>,
    ) -> SecurityResult<(Vec<RawRow>, usize)> {
        let mut written = Vec::new();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (mut seq, mut prev_hash) = self.head(&mut tx).await?;
        if let Some((known_seq, known_hash)) = last_known.as_ref() {
            let problem = if *known_seq > seq {
                Some(format!(
                    "rows {}..={known_seq} are missing from the end of the trail",
                    seq + 1
                ))
            } else {
                let at_known: Option<(String,)> =
                    sqlx::query_as("SELECT hash FROM security_audit WHERE seq = ?")
                        .bind(known_seq)
                        .fetch_optional(&mut *tx)
                        .await?;
                match at_known {
                    Some((hash,)) if !ct_eq(hash.as_bytes(), known_hash.as_bytes()) => {
                        Some(format!("row {known_seq} was replaced"))
                    }
                    // Absent: sealed and pruned; its checkpoint vouches for it.
                    _ => None,
                }
            };
            if let Some(problem) = problem {
                tracing::error!(%problem, "audit trail tampering detected");
                let alert = AuditEntry::custom(
                    ActorRef::system(),
                    TAMPER_ACTION,
                    "audit_log",
                    AuditOutcome::Failed,
                )
                .with_risk(aai_core::RiskLevel::Critical)
                .with_reason(problem)
                .with_details(
                    serde_json::json!({ "expected_head_seq": known_seq, "found_head_seq": seq }),
                );
                let raw = self
                    .insert_row(&mut tx, key, seq + 1, prev_hash, &alert)
                    .await?;
                seq = raw.seq;
                prev_hash = raw.hash.clone();
                written.push(raw);
            }
        }
        let lost: Vec<LostEntry> = self.lost_list().clone();
        if !lost.is_empty() {
            let marker = AuditEntry::custom(
                ActorRef::system(),
                GAP_ACTION,
                "audit_log",
                AuditOutcome::Failed,
            )
            .with_risk(aai_core::RiskLevel::High)
            .with_reason(format!(
                "{} audit {} could not be written; the trail is incomplete here",
                lost.len(),
                if lost.len() == 1 { "entry" } else { "entries" }
            ))
            .with_details(serde_json::json!({
                "lost": lost.len(),
                "entries": lost.iter().take(MAX_LOST_LISTED).collect::<Vec<_>>(),
            }));
            let raw = self
                .insert_row(&mut tx, key, seq + 1, prev_hash, &marker)
                .await?;
            seq = raw.seq;
            prev_hash = raw.hash.clone();
            written.push(raw);
        }
        if let Some(entry) = entry {
            let raw = self
                .insert_row(&mut tx, key, seq + 1, prev_hash, entry)
                .await?;
            written.push(raw);
        }
        tx.commit().await?;
        if !lost.is_empty() {
            // Only `note_lost` adds meanwhile, and only at the end.
            self.lost_list().drain(..lost.len());
        }
        Ok((written, lost.len()))
    }

    async fn insert_row(
        &self,
        conn: &mut sqlx::SqliteConnection,
        key: &AuditKey,
        seq: i64,
        prev_hash: String,
        entry: &AuditEntry,
    ) -> SecurityResult<RawRow> {
        let details = redact_json(&entry.details);
        let mut details_text = serde_json::to_string(&details)?;
        if details_text.len() > MAX_DETAILS_BYTES {
            details_text = serde_json::to_string(&serde_json::json!({
                "omitted": "details exceeded the audit size limit",
                "original_bytes": details_text.len(),
            }))?;
        }
        let mut raw = RawRow {
            seq,
            id: AuditId::new().to_string(),
            at: ts(self.clock.now()),
            actor_kind: entry.actor.kind().as_str().to_string(),
            actor_id: entry.actor.id().map(str::to_string),
            session_id: entry.actor.session_id().map(str::to_string),
            action: cut(&redact(&entry.action), 200),
            resource_kind: cut(&redact(&entry.resource_kind), 200),
            resource_id: entry.resource_id.as_deref().map(|r| cut(&redact(r), 500)),
            outcome: entry.outcome.as_str().to_string(),
            risk: entry.risk.map(|r| risk_str(r).to_string()),
            reason: entry
                .reason
                .as_deref()
                .map(|r| cut(&redact(r), MAX_REASON_CHARS)),
            company_id: entry.company_id.map(|c| c.to_string()),
            task_id: entry.task_id.map(|t| t.to_string()),
            run_id: entry.run_id.map(|r| r.to_string()),
            details: details_text,
            prev_hash,
            hash: String::new(),
            key_id: key.id.clone(),
            mac: String::new(),
        };
        raw.hash = raw.compute_hash();
        raw.mac = chain::row_mac(key.bytes.expose(), &raw.hash)?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO security_audit ({ROW_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(raw.seq)
        .bind(&raw.id)
        .bind(&raw.at)
        .bind(&raw.actor_kind)
        .bind(&raw.actor_id)
        .bind(&raw.session_id)
        .bind(&raw.action)
        .bind(&raw.resource_kind)
        .bind(&raw.resource_id)
        .bind(&raw.outcome)
        .bind(&raw.risk)
        .bind(&raw.reason)
        .bind(&raw.company_id)
        .bind(&raw.task_id)
        .bind(&raw.run_id)
        .bind(&raw.details)
        .bind(&raw.prev_hash)
        .bind(&raw.hash)
        .bind(&raw.key_id)
        .bind(&raw.mac)
        .execute(&mut *conn)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => SecurityError::AuditIntegrity(
                "another writer extended the audit chain at the same time; the entry was not written".into(),
            ),
            other => other.into(),
        })?;
        Ok(raw)
    }

    pub(crate) async fn segments(&self) -> SecurityResult<Vec<SegmentRow>> {
        let rows = sqlx::query(
            "SELECT id, first_seq, last_seq, entry_count, first_prev_hash, last_hash, export_sha256, sealed_at,
                    sealed_by_kind, sealed_by_id, key_id, mac
             FROM security_audit_segments ORDER BY first_seq",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| SegmentRow {
                id: r.get("id"),
                first_seq: r.get("first_seq"),
                last_seq: r.get("last_seq"),
                entry_count: r.get("entry_count"),
                first_prev_hash: r.get("first_prev_hash"),
                last_hash: r.get("last_hash"),
                export_sha256: r.get("export_sha256"),
                sealed_at: r.get("sealed_at"),
                sealed_by_kind: r.get("sealed_by_kind"),
                sealed_by_id: r.get("sealed_by_id"),
                key_id: r.get("key_id"),
                mac: r.get("mac"),
            })
            .collect())
    }
}
