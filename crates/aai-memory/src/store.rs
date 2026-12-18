//! SQL for the memory tables. Everything that touches the database lives
//! here; the service modules above it contain policy, not queries.
//!
//! Dynamic SQL is assembled only from constants and `?` placeholders; every
//! value (including FTS match expressions) is bound.

use crate::embed::{blob_to_vector, vector_to_blob};
use crate::lessons::{LessonOccurrence, LessonSignal};
use crate::model::{Kind, Memory, MemoryId, MemoryVersion, Scope, Source};
use crate::text;
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

const COLS: &str = "m.id, m.scope_level, m.scope_id, m.kind, m.title, m.content, m.tags, m.importance, m.confidence, \
     m.source, m.extra_sources, m.created_by, m.created_at, m.updated_at, m.last_accessed_at, m.access_count, \
     m.expires_at, m.superseded_by, m.version";

/// Relative weight of a keyword hit in the title, content and tags columns.
const BM25: &str = "bm25(memories_fts, 4.0, 1.0, 2.0)";

type Result<T> = std::result::Result<T, StorageError>;

/// A memory that may decay: id, importance, created, last decayed.
pub(crate) type DecayCandidate = (MemoryId, f32, DateTime<Utc>, Option<DateTime<Utc>>);

/// Row selection shared by listing, keyword search and vector search.
#[derive(Debug, Clone)]
pub(crate) struct Filter<'a> {
    /// Empty means all scopes.
    pub scopes: &'a [Scope],
    /// Empty means all kinds.
    pub kinds: &'a [Kind],
    /// All of these tags must be present.
    pub tags: &'a [String],
    pub include_superseded: bool,
    pub include_expired: bool,
    pub now: DateTime<Utc>,
}

impl Filter<'_> {
    /// A boolean SQL expression over alias `m`, plus the values to bind in order.
    fn sql(&self) -> (String, Vec<String>) {
        let mut conds: Vec<String> = Vec::new();
        let mut binds: Vec<String> = Vec::new();
        if !self.scopes.is_empty() {
            let one = "(m.scope_level = ? AND m.scope_id = ?)";
            conds.push(format!("({})", vec![one; self.scopes.len()].join(" OR ")));
            for s in self.scopes {
                binds.push(s.level().to_string());
                binds.push(s.id_string());
            }
        }
        if !self.kinds.is_empty() {
            conds.push(format!(
                "m.kind IN ({})",
                vec!["?"; self.kinds.len()].join(",")
            ));
            binds.extend(self.kinds.iter().map(|k| k.as_str().to_string()));
        }
        for tag in self.tags {
            conds.push(
                "EXISTS (SELECT 1 FROM json_each(m.tags) WHERE json_each.value = ?)".to_string(),
            );
            binds.push(tag.clone());
        }
        if !self.include_superseded {
            conds.push("m.superseded_by IS NULL".to_string());
        }
        if !self.include_expired {
            conds.push("(m.expires_at IS NULL OR m.expires_at > ?)".to_string());
            binds.push(ts(self.now));
        }
        if conds.is_empty() {
            conds.push("1 = 1".to_string());
        }
        (conds.join(" AND "), binds)
    }
}

/// A memory lacking an up-to-date vector for some embedder.
pub(crate) struct NeedsVector {
    pub id: MemoryId,
    pub title: String,
    pub content: String,
}

#[derive(Clone)]
pub(crate) struct Store {
    pool: SqlitePool,
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, m: &Memory) -> Result<()> {
        sqlx::query(
            "INSERT INTO memories (id, scope_level, scope_id, kind, title, content, tags, importance, confidence, source, \
             extra_sources, content_hash, created_by, created_at, updated_at, last_accessed_at, access_count, expires_at, \
             superseded_by, version) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(m.id.to_string())
        .bind(m.scope.level())
        .bind(m.scope.id_string())
        .bind(m.kind.as_str())
        .bind(&m.title)
        .bind(&m.content)
        .bind(serde_json::to_string(&m.tags)?)
        .bind(f64::from(m.importance))
        .bind(f64::from(m.confidence))
        .bind(serde_json::to_string(&m.source)?)
        .bind(serde_json::to_string(&m.additional_sources)?)
        .bind(text::content_hash(&m.content))
        .bind(m.created_by.map(|e| e.to_string()))
        .bind(ts(m.created_at))
        .bind(ts(m.updated_at))
        .bind(m.last_accessed_at.map(ts))
        .bind(m.access_count as i64)
        .bind(m.expires_at.map(ts))
        .bind(m.superseded_by.map(|s| s.to_string()))
        .bind(i64::from(m.version))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Persist the editable fields of `m`. When `prior` is given it is written
    /// to the version history in the same transaction.
    pub async fn update(&self, m: &Memory, prior: Option<&MemoryVersion>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        if let Some(p) = prior {
            sqlx::query(
                "INSERT INTO memory_versions (memory_id, version, kind, title, content, tags, importance, confidence, \
                 valid_from, replaced_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
            )
            .bind(m.id.to_string())
            .bind(i64::from(p.version))
            .bind(p.kind.as_str())
            .bind(&p.title)
            .bind(&p.content)
            .bind(serde_json::to_string(&p.tags)?)
            .bind(f64::from(p.importance))
            .bind(f64::from(p.confidence))
            .bind(ts(p.valid_from))
            .bind(ts(p.replaced_at))
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE memories SET kind=?, title=?, content=?, tags=?, importance=?, confidence=?, extra_sources=?, \
             content_hash=?, updated_at=?, last_accessed_at=?, access_count=?, expires_at=?, superseded_by=?, version=? \
             WHERE id=?",
        )
        .bind(m.kind.as_str())
        .bind(&m.title)
        .bind(&m.content)
        .bind(serde_json::to_string(&m.tags)?)
        .bind(f64::from(m.importance))
        .bind(f64::from(m.confidence))
        .bind(serde_json::to_string(&m.additional_sources)?)
        .bind(text::content_hash(&m.content))
        .bind(ts(m.updated_at))
        .bind(m.last_accessed_at.map(ts))
        .bind(m.access_count as i64)
        .bind(m.expires_at.map(ts))
        .bind(m.superseded_by.map(|s| s.to_string()))
        .bind(i64::from(m.version))
        .bind(m.id.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Insert a history row directly (import only).
    pub async fn insert_version(&self, id: MemoryId, v: &MemoryVersion) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO memory_versions (memory_id, version, kind, title, content, tags, importance, \
             confidence, valid_from, replaced_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(id.to_string())
        .bind(i64::from(v.version))
        .bind(v.kind.as_str())
        .bind(&v.title)
        .bind(&v.content)
        .bind(serde_json::to_string(&v.tags)?)
        .bind(f64::from(v.importance))
        .bind(f64::from(v.confidence))
        .bind(ts(v.valid_from))
        .bind(ts(v.replaced_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: MemoryId) -> Result<Option<Memory>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM memories m WHERE m.id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(memory_from_row).transpose()
    }

    /// Hard delete. Versions and vectors go by cascade, the FTS row by trigger.
    pub async fn delete(&self, id: MemoryId) -> Result<bool> {
        let r = sqlx::query("DELETE FROM memories WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_scope(&self, scope: Scope) -> Result<u64> {
        let r = sqlx::query("DELETE FROM memories WHERE scope_level = ? AND scope_id = ?")
            .bind(scope.level())
            .bind(scope.id_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }

    pub async fn delete_expired(&self, now: DateTime<Utc>) -> Result<u64> {
        let r =
            sqlx::query("DELETE FROM memories WHERE expires_at IS NOT NULL AND expires_at <= ?")
                .bind(ts(now))
                .execute(&self.pool)
                .await?;
        Ok(r.rows_affected())
    }

    /// Delete every superseded memory of a scope.
    pub async fn delete_superseded(&self, scope: Scope) -> Result<u64> {
        let r = sqlx::query("DELETE FROM memories WHERE scope_level = ? AND scope_id = ? AND superseded_by IS NOT NULL")
            .bind(scope.level())
            .bind(scope.id_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }

    /// The live (not superseded) memory of this scope and kind with exactly this normalised content.
    pub async fn find_by_hash(
        &self,
        scope: Scope,
        kind: Kind,
        hash: &str,
    ) -> Result<Option<Memory>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM memories m WHERE m.scope_level = ? AND m.scope_id = ? AND m.kind = ? \
             AND m.content_hash = ? AND m.superseded_by IS NULL ORDER BY m.seq LIMIT 1"
        )))
        .bind(scope.level())
        .bind(scope.id_string())
        .bind(kind.as_str())
        .bind(hash)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(memory_from_row).transpose()
    }

    pub async fn count(&self, filter: &Filter<'_>) -> Result<u64> {
        let (cond, binds) = filter.sql();
        let sql = format!("SELECT COUNT(*) FROM memories m WHERE {cond}");
        let mut q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        Ok(q.fetch_one(&self.pool).await?.max(0) as u64)
    }

    /// Newest first, strictly older than `before_seq` when given (keyset
    /// paging), then skipping `offset`. Returns the page and the `seq` of its
    /// last row.
    pub async fn list(
        &self,
        filter: &Filter<'_>,
        before_seq: Option<i64>,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<Memory>, Option<i64>)> {
        let (cond, binds) = filter.sql();
        let keyset = if before_seq.is_some() {
            " AND m.seq < ?"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {COLS}, m.seq FROM memories m WHERE {cond}{keyset} ORDER BY m.seq DESC LIMIT ? OFFSET ?"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        if let Some(seq) = before_seq {
            q = q.bind(seq);
        }
        let rows = q
            .bind(i64::from(limit))
            .bind(i64::from(offset))
            .fetch_all(&self.pool)
            .await?;
        let last = rows
            .last()
            .map(|r| r.try_get::<i64, _>("seq"))
            .transpose()?;
        let items = rows.iter().map(memory_from_row).collect::<Result<_>>()?;
        Ok((items, last))
    }

    /// Oldest first, unpaged: every memory matching the filter (export, consolidation).
    pub async fn all(&self, filter: &Filter<'_>) -> Result<Vec<Memory>> {
        let (cond, binds) = filter.sql();
        let sql = format!("SELECT {COLS} FROM memories m WHERE {cond} ORDER BY m.seq");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(memory_from_row).collect()
    }

    /// The most important matching memories (used when a query has no text).
    pub async fn top_by_importance(&self, filter: &Filter<'_>, limit: u32) -> Result<Vec<Memory>> {
        let (cond, binds) = filter.sql();
        let sql = format!(
            "SELECT {COLS} FROM memories m WHERE {cond} ORDER BY m.importance DESC, m.seq DESC LIMIT ?"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        let rows = q.bind(i64::from(limit)).fetch_all(&self.pool).await?;
        rows.iter().map(memory_from_row).collect()
    }

    /// FTS5 keyword search, best match first. Returns each memory with its raw
    /// bm25 value (negative; more negative is a better match).
    pub async fn keyword(
        &self,
        match_expr: &str,
        filter: &Filter<'_>,
        limit: u32,
    ) -> Result<Vec<(Memory, f64)>> {
        let (cond, binds) = filter.sql();
        let sql = format!(
            "SELECT {COLS}, {BM25} AS bm25_rank FROM memories_fts JOIN memories m ON m.seq = memories_fts.rowid \
             WHERE memories_fts MATCH ? AND {cond} ORDER BY bm25_rank, m.seq LIMIT ?"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(match_expr.to_string());
        for b in binds {
            q = q.bind(b);
        }
        let rows = q.bind(i64::from(limit)).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| Ok((memory_from_row(r)?, r.try_get::<f64, _>("bm25_rank")?)))
            .collect()
    }

    /// Vectors of the matching memories produced by exactly this embedder (id
    /// and dimension count). Vectors from any other embedder are never returned.
    pub async fn vectors_for(
        &self,
        filter: &Filter<'_>,
        embedder_id: &str,
        dimensions: usize,
    ) -> Result<Vec<(MemoryId, Vec<f32>)>> {
        let (cond, binds) = filter.sql();
        let sql = format!(
            "SELECT m.id, v.vector FROM memory_vectors v JOIN memories m ON m.id = v.memory_id \
             WHERE v.embedder_id = ? AND v.dimensions = ? AND {cond}"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(embedder_id.to_string())
            .bind(dimensions as i64);
        for b in binds {
            q = q.bind(b);
        }
        let rows = q.fetch_all(&self.pool).await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let id = parse_id(r.try_get("id")?)?;
            let blob: Vec<u8> = r.try_get("vector")?;
            let v = blob_to_vector(&blob)
                .filter(|v| v.len() == dimensions)
                .ok_or_else(|| StorageError::Corrupt(format!("vector of memory {id}")))?;
            out.push((id, v));
        }
        Ok(out)
    }

    pub async fn get_many(&self, ids: &[MemoryId]) -> Result<Vec<Memory>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {COLS} FROM memories m WHERE m.id IN ({})",
            vec!["?"; ids.len()].join(",")
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in ids {
            q = q.bind(id.to_string());
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(memory_from_row).collect()
    }

    pub async fn upsert_vector(
        &self,
        id: MemoryId,
        embedder_id: &str,
        vector: &[f32],
        text_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO memory_vectors (memory_id, embedder_id, dimensions, vector, content_hash, created_at) \
             VALUES (?,?,?,?,?,?) ON CONFLICT(memory_id, embedder_id) DO UPDATE SET dimensions = excluded.dimensions, \
             vector = excluded.vector, content_hash = excluded.content_hash, created_at = excluded.created_at",
        )
        .bind(id.to_string())
        .bind(embedder_id)
        .bind(vector.len() as i64)
        .bind(vector_to_blob(vector))
        .bind(text_hash)
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Up to `limit` memories with `seq > after_seq` whose vector for this
    /// embedder is missing. Returns the rows and the last seq scanned.
    pub async fn missing_vectors(
        &self,
        embedder_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<(Vec<(NeedsVector, Option<String>)>, Option<i64>)> {
        let rows = sqlx::query(
            "SELECT m.seq, m.id, m.title, m.content, v.content_hash AS vector_hash FROM memories m \
             LEFT JOIN memory_vectors v ON v.memory_id = m.id AND v.embedder_id = ? \
             WHERE m.seq > ? ORDER BY m.seq LIMIT ?",
        )
        .bind(embedder_id)
        .bind(after_seq)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        let mut last = None;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            last = Some(r.try_get::<i64, _>("seq")?);
            let needs = NeedsVector {
                id: parse_id(r.try_get("id")?)?,
                title: r.try_get("title")?,
                content: r.try_get("content")?,
            };
            out.push((needs, r.try_get("vector_hash")?));
        }
        Ok((out, last))
    }

    pub async fn delete_vectors_except(&self, keep_embedder_id: &str) -> Result<u64> {
        let r = sqlx::query("DELETE FROM memory_vectors WHERE embedder_id <> ?")
            .bind(keep_embedder_id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }

    pub async fn record_access(&self, ids: &[MemoryId], now: DateTime<Utc>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "UPDATE memories SET access_count = access_count + 1, last_accessed_at = ? WHERE id IN ({})",
            vec!["?"; ids.len()].join(",")
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(ts(now));
        for id in ids {
            q = q.bind(id.to_string());
        }
        q.execute(&self.pool).await?;
        Ok(())
    }

    /// Point `old` at its replacement (or clear the link). Does not count as an edit.
    pub async fn set_superseded(&self, old: MemoryId, new: Option<MemoryId>) -> Result<bool> {
        let r = sqlx::query("UPDATE memories SET superseded_by = ? WHERE id = ?")
            .bind(new.map(|n| n.to_string()))
            .bind(old.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Prior versions, oldest first.
    pub async fn history(&self, id: MemoryId) -> Result<Vec<MemoryVersion>> {
        let rows = sqlx::query(
            "SELECT version, kind, title, content, tags, importance, confidence, valid_from, replaced_at \
             FROM memory_versions WHERE memory_id = ? ORDER BY version",
        )
        .bind(id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(MemoryVersion {
                    version: r.try_get::<i64, _>("version")?.max(0) as u32,
                    kind: parse_kind(r.try_get("kind")?)?,
                    title: r.try_get("title")?,
                    content: r.try_get("content")?,
                    tags: serde_json::from_str(r.try_get("tags")?)?,
                    importance: r.try_get::<f64, _>("importance")? as f32,
                    confidence: r.try_get::<f64, _>("confidence")? as f32,
                    valid_from: parse_ts(r.try_get("valid_from")?)?,
                    replaced_at: parse_ts(r.try_get("replaced_at")?)?,
                })
            })
            .collect()
    }

    /// Never-accessed, live memories created before `created_before`, with the
    /// time decay was last applied to each. Instructions are exempt: a standing
    /// user instruction does not become less important by not being searched.
    ///
    /// One batch of at most `limit`, in `seq` order after `after_seq`; the
    /// batch's last `seq` is returned for the next call (`None` when empty).
    pub async fn decay_candidates(
        &self,
        created_before: DateTime<Utc>,
        after_seq: i64,
        limit: u32,
    ) -> Result<(Vec<DecayCandidate>, Option<i64>)> {
        let rows = sqlx::query(
            "SELECT seq, id, importance, created_at, decayed_at FROM memories \
             WHERE access_count = 0 AND superseded_by IS NULL AND kind <> 'instruction' AND created_at < ? \
             AND seq > ? ORDER BY seq LIMIT ?",
        )
        .bind(ts(created_before))
        .bind(after_seq)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        let last = rows
            .last()
            .map(|r| r.try_get::<i64, _>("seq"))
            .transpose()?;
        let batch = rows
            .iter()
            .map(|r| {
                let decayed: Option<String> = r.try_get("decayed_at")?;
                Ok((
                    parse_id(r.try_get("id")?)?,
                    r.try_get::<f64, _>("importance")? as f32,
                    parse_ts(r.try_get("created_at")?)?,
                    decayed.as_deref().map(parse_ts).transpose()?,
                ))
            })
            .collect::<Result<_>>()?;
        Ok((batch, last))
    }

    pub async fn set_decayed(
        &self,
        id: MemoryId,
        importance: f32,
        at: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query("UPDATE memories SET importance = ?, decayed_at = ? WHERE id = ?")
            .bind(f64::from(importance))
            .bind(ts(at))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn parse_id(s: String) -> Result<MemoryId> {
    s.parse()
        .map_err(|_| StorageError::Corrupt(format!("memory id {s:?}")))
}

fn parse_kind(s: String) -> Result<Kind> {
    Kind::parse(&s).ok_or_else(|| StorageError::Corrupt(format!("memory kind {s:?}")))
}

fn memory_from_row(r: &SqliteRow) -> Result<Memory> {
    let level: String = r.try_get("scope_level")?;
    let scope_id: String = r.try_get("scope_id")?;
    let created_by: Option<String> = r.try_get("created_by")?;
    let last_accessed: Option<String> = r.try_get("last_accessed_at")?;
    let expires: Option<String> = r.try_get("expires_at")?;
    let superseded: Option<String> = r.try_get("superseded_by")?;
    let source: Source = serde_json::from_str(r.try_get("source")?)?;
    Ok(Memory {
        id: parse_id(r.try_get("id")?)?,
        scope: Scope::from_parts(&level, &scope_id)
            .ok_or_else(|| StorageError::Corrupt(format!("memory scope {level}:{scope_id}")))?,
        kind: parse_kind(r.try_get("kind")?)?,
        title: r.try_get("title")?,
        content: r.try_get("content")?,
        tags: serde_json::from_str(r.try_get("tags")?)?,
        importance: r.try_get::<f64, _>("importance")? as f32,
        confidence: r.try_get::<f64, _>("confidence")? as f32,
        source,
        additional_sources: serde_json::from_str(r.try_get("extra_sources")?)?,
        created_by: created_by
            .map(|s| {
                s.parse()
                    .map_err(|_| StorageError::Corrupt(format!("employee id {s:?}")))
            })
            .transpose()?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
        last_accessed_at: last_accessed.as_deref().map(parse_ts).transpose()?,
        access_count: r.try_get::<i64, _>("access_count")?.max(0) as u64,
        expires_at: expires.as_deref().map(parse_ts).transpose()?,
        superseded_by: superseded.map(parse_id).transpose()?,
        version: r.try_get::<i64, _>("version")?.max(0) as u32,
    })
}

// ----- lessons (migration 0025) ---------------------------------------------

impl Store {
    /// Record that a review taught (or re-taught) a lesson. With a
    /// `decision_ref`, a second row for the same employee, task, decision and
    /// signal is ignored; returns whether a row was written.
    pub async fn insert_lesson_occurrence(
        &self,
        memory: MemoryId,
        employee: EmployeeId,
        o: &LessonOccurrence,
    ) -> Result<bool> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO memory_lesson_occurrences \
             (memory_id, employee_id, signal, task_id, decision_ref, reviewer, note, recorded_at) \
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(memory.to_string())
        .bind(employee.to_string())
        .bind(o.signal.as_str())
        .bind(o.task.map(|t| t.to_string()))
        .bind(o.decision_ref.as_deref())
        .bind(serde_json::to_string(&o.reviewer)?)
        .bind(o.note.as_deref())
        .bind(ts(o.recorded_at))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// The lesson an already-recorded review decision went into, if any.
    pub async fn lesson_for_decision(
        &self,
        employee: EmployeeId,
        task: TaskId,
        decision_ref: &str,
        signal: LessonSignal,
    ) -> Result<Option<MemoryId>> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT memory_id FROM memory_lesson_occurrences \
             WHERE employee_id = ? AND task_id = ? AND decision_ref = ? AND signal = ? LIMIT 1",
        )
        .bind(employee.to_string())
        .bind(task.to_string())
        .bind(decision_ref)
        .bind(signal.as_str())
        .fetch_optional(&self.pool)
        .await?;
        id.map(parse_id).transpose()
    }

    /// Occurrences of the given lessons, oldest first.
    pub async fn lesson_occurrences(
        &self,
        ids: &[MemoryId],
    ) -> Result<Vec<(MemoryId, LessonOccurrence)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT memory_id, signal, task_id, decision_ref, reviewer, note, recorded_at \
             FROM memory_lesson_occurrences WHERE memory_id IN ({}) ORDER BY seq",
            vec!["?"; ids.len()].join(",")
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in ids {
            q = q.bind(id.to_string());
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| {
                let signal: String = r.try_get("signal")?;
                let task: Option<String> = r.try_get("task_id")?;
                let reviewer: String = r.try_get("reviewer")?;
                Ok((
                    parse_id(r.try_get("memory_id")?)?,
                    LessonOccurrence {
                        signal: LessonSignal::parse(&signal).ok_or_else(|| {
                            StorageError::Corrupt(format!("lesson signal {signal:?}"))
                        })?,
                        task: task
                            .map(|t| {
                                t.parse::<uuid::Uuid>()
                                    .map(TaskId::from)
                                    .map_err(|_| StorageError::Corrupt(format!("task id {t:?}")))
                            })
                            .transpose()?,
                        decision_ref: r.try_get("decision_ref")?,
                        reviewer: serde_json::from_str(&reviewer)?,
                        note: r.try_get("note")?,
                        recorded_at: parse_ts(r.try_get("recorded_at")?)?,
                    },
                ))
            })
            .collect()
    }

    /// The stored learning switch of an employee; `None` when never set.
    pub async fn learning_setting(&self, employee: EmployeeId) -> Result<Option<bool>> {
        let v: Option<i64> = sqlx::query_scalar(
            "SELECT enabled FROM employee_learning_settings WHERE employee_id = ?",
        )
        .bind(employee.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(v.map(|v| v != 0))
    }

    pub async fn set_learning_setting(
        &self,
        employee: EmployeeId,
        enabled: bool,
        updated_by: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO employee_learning_settings (employee_id, enabled, updated_at, updated_by) \
             VALUES (?,?,?,?) ON CONFLICT(employee_id) DO UPDATE SET \
             enabled = excluded.enabled, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
        )
        .bind(employee.to_string())
        .bind(i64::from(enabled))
        .bind(ts(now))
        .bind(updated_by)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
