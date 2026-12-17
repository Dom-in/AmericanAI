//! Hybrid retrieval: FTS5 keyword search fused with vector similarity and
//! re-ranked by importance, recency, usage and scope proximity.
//!
//! # Ranking
//!
//! Candidates are the union of (a) the best FTS5 matches and (b) the memories
//! whose vector is similar enough to the query vector, both restricted to the
//! scopes, kinds and tags of the query. Each candidate gets six components in
//! 0..=1 and the score is their weighted sum (see [`RankWeights`]):
//!
//! | component   | definition |
//! |-------------|------------|
//! | keyword     | `bm25(hit) / bm25(best hit of this query)`; 0 if no keyword match |
//! | semantic    | cosine(query, memory) clamped to 0..=1; 0 without comparable vectors |
//! | importance  | the memory's importance |
//! | recency     | `0.5 ^ (days since last edit or access / half-life)` |
//! | frequency   | `ln(1 + access_count) / ln(1 + saturation)`, capped at 1 |
//! | scope       | `1 - position / count` of the memory's scope in `Query::scopes` |
//!
//! A weighted sum of normalised scores is used rather than reciprocal rank
//! fusion because four of the six signals are absolute properties of a memory,
//! not rankings, and because it keeps the per-result breakdown directly
//! explainable in the inspection UI.

use crate::config::RankWeights;
use crate::embed::{cosine, embed_checked};
use crate::error::{MemoryError, MemoryResult};
use crate::model::{Kind, Memory, MemoryId, Scope, normalise_tags};
use crate::service::{MemoryService, now};
use crate::store::Filter;
use crate::text;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A retrieval request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Query {
    /// Free text. Never interpreted as FTS syntax. Empty text returns the most
    /// important memories of the scopes.
    pub text: String,
    /// The scopes to search, closest first. Must not be empty: a search never
    /// reaches outside the scopes it names, which is what isolates employees
    /// and projects from each other.
    pub scopes: Vec<Scope>,
    /// Empty means every kind.
    pub kinds: Vec<Kind>,
    /// A memory must carry all of these tags.
    pub tags: Vec<String>,
    /// 1 - 200.
    pub limit: usize,
    pub include_superseded: bool,
    pub include_expired: bool,
}

impl Query {
    pub fn new(text: impl Into<String>, scopes: impl IntoIterator<Item = Scope>) -> Self {
        Self {
            text: text.into(),
            scopes: scopes.into_iter().collect(),
            kinds: Vec::new(),
            tags: Vec::new(),
            limit: 10,
            include_superseded: false,
            include_expired: false,
        }
    }

    pub fn kinds(mut self, kinds: impl IntoIterator<Item = Kind>) -> Self {
        self.kinds = kinds.into_iter().collect();
        self
    }

    pub fn tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    pub fn include_superseded(mut self, yes: bool) -> Self {
        self.include_superseded = yes;
        self
    }

    pub fn include_expired(mut self, yes: bool) -> Self {
        self.include_expired = yes;
        self
    }
}

/// Why a result scored what it scored. Components are in 0..=1 before weighting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub keyword: f32,
    /// Raw FTS5 bm25 (negative; more negative is better). `None` if the memory did not match by keyword.
    pub bm25: Option<f64>,
    pub semantic: f32,
    /// Raw cosine similarity. `None` when no comparable vector exists.
    pub cosine: Option<f32>,
    pub importance: f32,
    pub recency: f32,
    pub frequency: f32,
    pub scope_proximity: f32,
    /// The weighted sum; equals the hit's `score`.
    pub total: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub memory: Memory,
    pub score: f32,
    pub breakdown: ScoreBreakdown,
}

/// Whether vector similarity took part in a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum SemanticStatus {
    /// Query and memory vectors from this embedder were compared.
    Used(String),
    /// The service has no embedder.
    NotConfigured,
    /// The query had no text to embed.
    NoQueryText,
    /// The embedder failed; results are keyword-only. Carries the error text.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    /// Best first.
    pub hits: Vec<SearchHit>,
    pub semantic: SemanticStatus,
}

impl SearchResults {
    pub fn memories(&self) -> impl Iterator<Item = &Memory> {
        self.hits.iter().map(|h| &h.memory)
    }
}

impl MemoryService {
    /// Ranked hybrid search. Records an access (`last_accessed_at`,
    /// `access_count`) for every memory actually returned; the returned
    /// memories show the values from before this access.
    pub async fn search(&self, query: Query) -> MemoryResult<SearchResults> {
        let now = now();
        let results = self
            .search_at(&query, self.config.search_weights, now)
            .await?;
        let ids: Vec<MemoryId> = results.hits.iter().map(|h| h.memory.id).collect();
        self.store.record_access(&ids, now).await?;
        Ok(results)
    }

    /// Search without recording access; `context_for` records access only for
    /// the memories it finally selects.
    pub(crate) async fn search_at(
        &self,
        query: &Query,
        weights: RankWeights,
        now: DateTime<Utc>,
    ) -> MemoryResult<SearchResults> {
        if query.scopes.is_empty() {
            return Err(MemoryError::Invalid(
                "a search must name at least one scope".into(),
            ));
        }
        if query.limit == 0 || query.limit > 200 {
            return Err(MemoryError::Invalid(format!(
                "search limit must be 1-200, got {}",
                query.limit
            )));
        }
        let tags = normalise_tags(&query.tags);
        let filter = Filter {
            scopes: &query.scopes,
            kinds: &query.kinds,
            tags: &tags,
            include_superseded: query.include_superseded,
            include_expired: query.include_expired,
            now,
        };
        let candidate_limit = (query.limit * 4).clamp(40, 400) as u32;
        let text = query.text.trim();

        let mut candidates: HashMap<MemoryId, Candidate> = HashMap::new();
        let mut semantic = if self.embedder.is_some() {
            SemanticStatus::NoQueryText
        } else {
            SemanticStatus::NotConfigured
        };

        if text.is_empty() {
            for m in self
                .store
                .top_by_importance(&filter, candidate_limit)
                .await?
            {
                candidates.insert(
                    m.id,
                    Candidate {
                        memory: m,
                        bm25: None,
                        cosine: None,
                    },
                );
            }
        } else {
            if let Some(expr) = text::fts_match_expression(text) {
                for (m, bm25) in self.store.keyword(&expr, &filter, candidate_limit).await? {
                    candidates.insert(
                        m.id,
                        Candidate {
                            memory: m,
                            bm25: Some(bm25),
                            cosine: None,
                        },
                    );
                }
            }
            if let Some(embedder) = self.embedder.as_deref() {
                match embed_checked(embedder, &[text.to_string()]).await {
                    Ok(mut vectors) => {
                        semantic = SemanticStatus::Used(embedder.id().to_string());
                        let query_vector = vectors.pop().unwrap_or_default();
                        // Brute-force cosine over the vectors of the filtered
                        // set. This is where an ANN index would slot in.
                        let mut scored: Vec<(MemoryId, f32)> = self
                            .store
                            .vectors_for(&filter, embedder.id(), embedder.dimensions())
                            .await?
                            .into_iter()
                            .map(|(id, v)| (id, cosine(&query_vector, &v)))
                            .collect();
                        for (id, c) in &scored {
                            if let Some(cand) = candidates.get_mut(id) {
                                cand.cosine = Some(*c);
                            }
                        }
                        scored.retain(|(id, c)| {
                            *c >= self.config.min_semantic_similarity
                                && !candidates.contains_key(id)
                        });
                        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                        scored.truncate(candidate_limit as usize);
                        let ids: Vec<MemoryId> = scored.iter().map(|(id, _)| *id).collect();
                        let by_id: HashMap<MemoryId, f32> = scored.into_iter().collect();
                        for m in self.store.get_many(&ids).await? {
                            let cosine = by_id.get(&m.id).copied();
                            candidates.insert(
                                m.id,
                                Candidate {
                                    memory: m,
                                    bm25: None,
                                    cosine,
                                },
                            );
                        }
                    }
                    Err(e) => {
                        tracing::warn!(embedder = embedder.id(), error = %e, "query embedding failed; keyword-only search");
                        semantic = SemanticStatus::Failed(e.to_string());
                    }
                }
            }
        }

        // bm25 is negative; the best hit has the smallest value.
        let best_bm25 = candidates
            .values()
            .filter_map(|c| c.bm25)
            .fold(0.0f64, f64::min);
        let mut hits: Vec<SearchHit> = candidates
            .into_values()
            .map(|c| {
                let breakdown = self.score(&c, &query.scopes, best_bm25, weights, now);
                SearchHit {
                    memory: c.memory,
                    score: breakdown.total,
                    breakdown,
                }
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.memory.created_at.cmp(&a.memory.created_at))
                .then(a.memory.id.cmp(&b.memory.id))
        });
        hits.truncate(query.limit);
        Ok(SearchResults { hits, semantic })
    }

    fn score(
        &self,
        c: &Candidate,
        scopes: &[Scope],
        best_bm25: f64,
        w: RankWeights,
        now: DateTime<Utc>,
    ) -> ScoreBreakdown {
        let m = &c.memory;
        let keyword = match c.bm25 {
            Some(b) if best_bm25 < 0.0 => ((b / best_bm25) as f32).clamp(0.0, 1.0),
            // A match that bm25 scores as 0 (term present in every row) still matched.
            Some(_) => 1.0,
            None => 0.0,
        };
        let semantic = c.cosine.map_or(0.0, |x| x.clamp(0.0, 1.0));
        let last_touch = m
            .last_accessed_at
            .map_or(m.updated_at, |a| a.max(m.updated_at));
        let age_days = (now - last_touch).num_seconds().max(0) as f32 / 86_400.0;
        let recency = 0.5f32.powf(age_days / self.config.recency_half_life_days.max(0.01));
        let saturation = (1.0 + self.config.frequency_saturation.max(1) as f32).ln();
        let frequency = ((1.0 + m.access_count as f32).ln() / saturation).min(1.0);
        let scope_proximity = scopes
            .iter()
            .position(|s| *s == m.scope)
            .map_or(0.0, |i| 1.0 - i as f32 / scopes.len() as f32);
        let total = w.keyword * keyword
            + w.semantic * semantic
            + w.importance * m.importance
            + w.recency * recency
            + w.frequency * frequency
            + w.scope * scope_proximity;
        ScoreBreakdown {
            keyword,
            bm25: c.bm25,
            semantic,
            cosine: c.cosine,
            importance: m.importance,
            recency,
            frequency,
            scope_proximity,
            total,
        }
    }
}

struct Candidate {
    memory: Memory,
    bm25: Option<f64>,
    cosine: Option<f32>,
}
