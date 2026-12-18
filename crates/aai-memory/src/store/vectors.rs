//! Keyword search, embedding vectors and access tracking.

use super::*;

impl Store {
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
}
