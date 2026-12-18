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

pub(crate) struct SegmentRow {
    pub id: String,
    pub first_seq: i64,
    pub last_seq: i64,
    pub entry_count: i64,
    pub first_prev_hash: String,
    pub last_hash: String,
    pub export_sha256: String,
    pub sealed_at: String,
    pub sealed_by_kind: String,
    pub sealed_by_id: Option<String>,
    pub key_id: String,
    pub mac: String,
}

impl SegmentRow {
    pub(crate) fn fields(&self) -> SegmentFields<'_> {
        SegmentFields {
            id: &self.id,
            first_seq: self.first_seq,
            last_seq: self.last_seq,
            entry_count: self.entry_count,
            first_prev_hash: &self.first_prev_hash,
            last_hash: &self.last_hash,
            export_sha256: &self.export_sha256,
            sealed_at: &self.sealed_at,
            sealed_by_kind: &self.sealed_by_kind,
            sealed_by_id: self.sealed_by_id.as_deref(),
        }
    }
}

pub(crate) fn raw_from_row(r: &sqlx::sqlite::SqliteRow) -> RawRow {
    RawRow {
        seq: r.get("seq"),
        id: r.get("id"),
        at: r.get("at"),
        actor_kind: r.get("actor_kind"),
        actor_id: r.get("actor_id"),
        session_id: r.get("session_id"),
        action: r.get("action"),
        resource_kind: r.get("resource_kind"),
        resource_id: r.get("resource_id"),
        outcome: r.get("outcome"),
        risk: r.get("risk"),
        reason: r.get("reason"),
        company_id: r.get("company_id"),
        task_id: r.get("task_id"),
        run_id: r.get("run_id"),
        details: r.get("details"),
        prev_hash: r.get("prev_hash"),
        hash: r.get("hash"),
        key_id: r.get("key_id"),
        mac: r.get("mac"),
    }
}

pub(crate) fn record_from_raw(raw: RawRow) -> SecurityResult<AuditRecord> {
    let corrupt = |what: &str, v: &str| {
        SecurityError::Storage(StorageError::Corrupt(format!("audit {what} {v:?}")))
    };
    Ok(AuditRecord {
        seq: raw.seq,
        id: raw
            .id
            .parse::<AuditId>()
            .map_err(|_| corrupt("id", &raw.id))?,
        at: parse_ts(&raw.at)?,
        actor: ActorRef::from_stored(
            ActorKind::parse(&raw.actor_kind)
                .ok_or_else(|| corrupt("actor kind", &raw.actor_kind))?,
            raw.actor_id,
            raw.session_id,
        ),
        action: raw.action,
        resource_kind: raw.resource_kind,
        resource_id: raw.resource_id,
        outcome: AuditOutcome::parse(&raw.outcome)
            .ok_or_else(|| corrupt("outcome", &raw.outcome))?,
        risk: raw
            .risk
            .as_deref()
            .map(|r| parse_risk(r).ok_or_else(|| corrupt("risk", r)))
            .transpose()?,
        reason: raw.reason,
        company_id: raw.company_id,
        task_id: raw.task_id,
        run_id: raw.run_id,
        details: serde_json::from_str(&raw.details)?,
        prev_hash: raw.prev_hash,
        hash: raw.hash,
        key_id: raw.key_id,
        mac: raw.mac,
    })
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

    fn lost_list(&self) -> std::sync::MutexGuard<'_, Vec<LostEntry>> {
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

    async fn provider_get(&self, name: &'static str) -> SecurityResult<Option<Secret<String>>> {
        let keys = self.keys.clone();
        tokio::task::spawn_blocking(move || keys.get(name))
            .await
            .map_err(|e| SecurityError::Internal(format!("key store task: {e}")))?
            .map_err(|e| SecurityError::KeyStore(e.0))
    }

    async fn provider_set(&self, name: &'static str, value: Secret<String>) -> SecurityResult<()> {
        let keys = self.keys.clone();
        tokio::task::spawn_blocking(move || keys.set(name, &value))
            .await
            .map_err(|e| SecurityError::Internal(format!("key store task: {e}")))?
            .map_err(|e| SecurityError::KeyStore(e.0))
    }

    /// The HMAC key, loaded from the key store or created on first use.
    ///
    /// If the key store has no key although audit rows exist, a new key is
    /// created (the app must keep working) and verification will report the
    /// old rows as `UnknownKey`. The event is logged at error level.
    pub(crate) async fn key(&self) -> SecurityResult<Arc<AuditKey>> {
        let key = self
            .key
            .get_or_try_init(|| async {
                if let Some(stored) = self.provider_get(AUDIT_KEY_NAME).await? {
                    let bytes = unhex(stored.expose())
                        .filter(|b| b.len() == 32)
                        .ok_or_else(|| SecurityError::KeyStore("the stored audit key is malformed".into()))?;
                    let id = chain::key_id(&bytes);
                    return Ok::<_, SecurityError>(Arc::new(AuditKey { bytes: Secret::new(bytes), id }));
                }
                let fresh: [u8; 32] = random_bytes()?;
                self.provider_set(AUDIT_KEY_NAME, Secret::new(hex(&fresh))).await?;
                let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_audit").fetch_one(&self.pool).await?;
                if rows > 0 {
                    tracing::error!(rows, "audit HMAC key was missing from the key store; a new key was created and existing rows can no longer be authenticated");
                }
                let id = chain::key_id(&fresh);
                Ok(Arc::new(AuditKey { bytes: Secret::new(fresh.to_vec()), id }))
            })
            .await?;
        Ok(key.clone())
    }

    /// Where the chain currently ends: `(seq, hash)` of the newest row, or of
    /// the newest sealed segment when the table is empty, or genesis.
    pub(crate) async fn head(
        &self,
        conn: &mut sqlx::SqliteConnection,
    ) -> SecurityResult<(i64, String)> {
        let row: Option<(i64, String)> =
            sqlx::query_as("SELECT seq, hash FROM security_audit ORDER BY seq DESC LIMIT 1")
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(head) = row {
            return Ok(head);
        }
        let seg: Option<(i64, String)> =
            sqlx::query_as("SELECT last_seq, last_hash FROM security_audit_segments ORDER BY last_seq DESC LIMIT 1")
                .fetch_optional(&mut *conn)
                .await?;
        Ok(seg.unwrap_or((0, GENESIS_HASH.to_string())))
    }

    async fn read_anchor(&self) -> SecurityResult<Option<(i64, String)>> {
        let Some(stored) = self.provider_get(AUDIT_ANCHOR_NAME).await? else {
            return Ok(None);
        };
        let parsed = stored
            .expose()
            .split_once(':')
            .and_then(|(seq, hash)| Some((seq.parse::<i64>().ok()?, hash.to_string())));
        parsed
            .map(Some)
            .ok_or_else(|| SecurityError::KeyStore("the stored audit anchor is malformed".into()))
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
                    let raw = raw_from_row(r);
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
