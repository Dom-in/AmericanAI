//! Supersession, version history and decay.

use super::*;

impl Store {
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
