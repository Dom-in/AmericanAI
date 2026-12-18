//! Duplicate detection and merging.

use super::*;

impl MemoryService {
    /// Find the live, unexpired memory of the same scope and kind that holds
    /// the same knowledge as `candidate`, if any.
    pub(crate) async fn find_duplicate(
        &self,
        candidate: &Memory,
        vector: Option<&[f32]>,
        now: DateTime<Utc>,
    ) -> MemoryResult<Option<DuplicateMatch>> {
        let hash = text::content_hash(&candidate.content);
        if let Some(existing) = self
            .store
            .find_by_hash(candidate.scope, candidate.kind, &hash)
            .await?
            && !existing.is_expired_at(now)
            && existing.id != candidate.id
        {
            return Ok(Some(DuplicateMatch::Same(existing)));
        }

        let scopes = [candidate.scope];
        let kinds = [candidate.kind];
        let filter = Filter {
            scopes: &scopes,
            kinds: &kinds,
            tags: &[],
            include_superseded: false,
            include_expired: false,
            now,
        };
        // Near-duplicates share most of their words, so the best keyword
        // matches are a sufficient candidate set; vectors add candidates that
        // differ in inflection or spelling.
        let mut pool: Vec<(Memory, Option<f32>)> = Vec::new();
        if let Some(expr) = text::fts_match_expression(&candidate.content) {
            for (m, _) in self.store.keyword(&expr, &filter, 25).await? {
                pool.push((m, None));
            }
        }
        if let (Some(embedder), Some(query)) = (self.embedder.as_deref(), vector) {
            let mut scored: Vec<(MemoryId, f32)> = self
                .store
                .vectors_for(&filter, embedder.id(), embedder.dimensions())
                .await?
                .into_iter()
                .map(|(id, v)| (id, cosine(query, &v)))
                .filter(|(_, c)| *c >= self.config.embedding_duplicate_cosine)
                .collect();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            scored.truncate(10);
            let missing: Vec<MemoryId> = scored
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| !pool.iter().any(|(m, _)| m.id == *id))
                .collect();
            for m in self.store.get_many(&missing).await? {
                pool.push((m, None));
            }
            for (m, c) in &mut pool {
                *c = scored.iter().find(|(id, _)| *id == m.id).map(|(_, c)| *c);
            }
        }

        let new_tokens = text::token_set(&candidate.content);
        let mut best: Option<(f32, Memory)> = None;
        for (m, cos) in pool {
            if m.id == candidate.id {
                continue;
            }
            let j = text::jaccard(&new_tokens, &text::token_set(&m.content));
            let lexical = j >= self.config.near_duplicate_jaccard;
            let semantic = cos.is_some_and(|c| c >= self.config.embedding_duplicate_cosine)
                && j >= self.config.embedding_duplicate_min_jaccard;
            if !(lexical || semantic) {
                continue;
            }
            let better = match &best {
                None => true,
                Some((bj, bm)) => j > *bj || (j == *bj && m.id < bm.id),
            };
            if better {
                best = Some((j, m));
            }
        }
        Ok(best.map(|(_, existing)| {
            let adds = text::containment(&new_tokens, &text::token_set(&existing.content)) < 1.0;
            if adds {
                DuplicateMatch::Extends(existing)
            } else {
                DuplicateMatch::Same(existing)
            }
        }))
    }

    /// Fold a duplicate into the memory that already holds the knowledge:
    /// raise importance, count an access, keep the extra provenance and tags.
    pub(crate) async fn strengthen(
        &self,
        mut existing: Memory,
        duplicate: &Memory,
        now: DateTime<Utc>,
    ) -> MemoryResult<Memory> {
        absorb_metadata(
            &mut existing,
            duplicate,
            self.config.duplicate_importance_bump,
        );
        existing.access_count += 1;
        existing.last_accessed_at = Some(now);
        self.store.update(&existing, None).await?;
        Ok(existing)
    }

    /// Extend a near-duplicate with the distinct statements of the candidate.
    pub(super) async fn merge_into(
        &self,
        existing: Memory,
        candidate: &Memory,
        now: DateTime<Utc>,
    ) -> MemoryResult<Merge> {
        // Lossless by construction: when the candidate says everything the
        // existing memory says (and more) it replaces the text; otherwise every
        // candidate sentence containing a word the memory lacks is appended.
        let old_tokens = text::token_set(&existing.content);
        let new_tokens = text::token_set(&candidate.content);
        let merged = if text::containment(&old_tokens, &new_tokens) >= 1.0 {
            candidate.content.clone()
        } else {
            merge_texts_at(&[existing.content.clone(), candidate.content.clone()], 1.0)
        };
        if merged == existing.content || self.check_policy(&existing.title, &merged).is_err() {
            // Nothing distinct to add, or the result would break the size
            // limit: treat as a plain duplicate rather than store a second copy.
            return Ok(Merge::TooLarge(
                self.strengthen(existing, candidate, now).await?,
            ));
        }
        let prior = version_of(&existing, now);
        let mut m = existing;
        m.content = merged;
        absorb_metadata(&mut m, candidate, self.config.duplicate_importance_bump);
        m.version += 1;
        m.updated_at = now;
        self.store.update(&m, Some(&prior)).await?;
        self.refresh_vector(&m, now).await?;
        Ok(Merge::Merged(m))
    }
}

pub(super) enum Merge {
    Merged(Memory),
    /// Not merged; the existing memory was strengthened instead.
    TooLarge(Memory),
}
