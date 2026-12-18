//! Embedding: reindexing, pruning vectors and refreshing one memory's vector.

use super::*;

impl MemoryService {
    /// Compute and store vectors for every memory that lacks an up-to-date one
    /// from `embedder`. Run after switching embedders (search ignores vectors
    /// from any other embedder) or after an embedding outage.
    pub async fn reindex(&self, embedder: &dyn Embedder) -> MemoryResult<ReindexReport> {
        const BATCH: u32 = 64;
        let mut report = ReindexReport::default();
        let mut after = 0i64;
        loop {
            let (rows, last) = self
                .store
                .missing_vectors(embedder.id(), after, BATCH)
                .await?;
            let Some(last) = last else { break };
            after = last;
            let mut ids = Vec::new();
            let mut texts = Vec::new();
            let mut hashes = Vec::new();
            for (row, stored_hash) in rows {
                let text = embedding_text(&row.title, &row.content);
                let hash = text::content_hash(&text);
                if stored_hash.as_deref() == Some(hash.as_str()) {
                    report.already_current += 1;
                    continue;
                }
                ids.push(row.id);
                texts.push(text);
                hashes.push(hash);
            }
            let vectors = embed_checked(embedder, &texts).await?;
            let now = now();
            for ((id, v), hash) in ids.iter().zip(&vectors).zip(&hashes) {
                self.store
                    .upsert_vector(*id, embedder.id(), v, hash, now)
                    .await?;
                report.embedded += 1;
            }
        }
        Ok(report)
    }

    /// Delete vectors produced by embedders other than `keep_embedder_id`.
    pub async fn prune_vectors(&self, keep_embedder_id: &str) -> MemoryResult<u64> {
        Ok(self.store.delete_vectors_except(keep_embedder_id).await?)
    }
    /// Embed one text with the active embedder. An embedding failure must not
    /// lose the knowledge being stored, so it is logged and the memory is
    /// stored without a vector (keyword search still finds it; `reindex`
    /// backfills the vector later).
    pub(crate) async fn embed_text(&self, text: &str) -> Option<Vec<f32>> {
        let embedder = self.embedder.as_deref()?;
        match embed_checked(embedder, &[text.to_string()]).await {
            Ok(mut v) => v.pop(),
            Err(e) => {
                tracing::warn!(embedder = embedder.id(), error = %e, "embedding failed; continuing without a vector");
                None
            }
        }
    }

    /// Recompute the vector of a memory whose text changed.
    pub(crate) async fn refresh_vector(&self, m: &Memory, now: DateTime<Utc>) -> MemoryResult<()> {
        let Some(embedder) = self.embedder.as_deref() else {
            return Ok(());
        };
        let text = embedding_text(&m.title, &m.content);
        if let Some(v) = self.embed_text(&text).await {
            self.store
                .upsert_vector(m.id, embedder.id(), &v, &text::content_hash(&text), now)
                .await?;
        }
        Ok(())
    }
}
