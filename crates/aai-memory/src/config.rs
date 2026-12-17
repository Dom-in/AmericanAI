//! Tunable thresholds and ranking weights.

use crate::policy::StorePolicy;
use serde::{Deserialize, Serialize};

/// Weights of the ranking signals. The final score of a search hit is the
/// plain weighted sum `Σ weight × component`, every component being in 0..=1,
/// so with weights summing to 1 the score is in 0..=1 too.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RankWeights {
    /// Keyword relevance: the hit's FTS5 bm25 relative to the best bm25 of the query.
    pub keyword: f32,
    /// Cosine similarity between query and memory vectors (same embedder only).
    pub semantic: f32,
    pub importance: f32,
    /// Exponential decay of the time since the memory was last edited or used.
    pub recency: f32,
    /// How often the memory has been retrieved (logarithmic, saturating).
    pub frequency: f32,
    /// Position of the memory's scope in the query's scope list (first = closest).
    pub scope: f32,
}

impl RankWeights {
    /// Default for free search: relevance dominates.
    pub const SEARCH: Self = Self {
        keyword: 0.40,
        semantic: 0.20,
        importance: 0.15,
        recency: 0.10,
        frequency: 0.05,
        scope: 0.10,
    };

    /// Default for context assembly: scope proximity matters as much as
    /// keyword relevance, so task and project knowledge wins over general
    /// company knowledge of similar relevance.
    pub const CONTEXT: Self = Self {
        keyword: 0.30,
        semantic: 0.15,
        importance: 0.15,
        recency: 0.05,
        frequency: 0.05,
        scope: 0.30,
    };
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryConfig {
    /// What may be stored at all.
    pub policy: StorePolicy,
    /// Token-set Jaccard similarity at or above which two memories of the same
    /// scope and kind are near-duplicates.
    pub near_duplicate_jaccard: f32,
    /// Embedding cosine at or above which two memories are near-duplicates,
    /// provided their Jaccard similarity is at least `embedding_duplicate_min_jaccard`.
    pub embedding_duplicate_cosine: f32,
    /// Lexical floor for embedding-based duplicate detection, so that vector
    /// similarity alone never merges memories that share few words.
    pub embedding_duplicate_min_jaccard: f32,
    /// Added to importance when a memory is learned again.
    pub duplicate_importance_bump: f32,
    /// Jaccard similarity at or above which `consolidate` clusters two memories.
    pub consolidation_jaccard: f32,
    /// Fraction of the smaller memory's tokens that must appear in the larger
    /// one for `consolidate` to treat them as overlapping.
    pub consolidation_containment: f32,
    pub search_weights: RankWeights,
    pub context_weights: RankWeights,
    /// Half-life, in days, of the recency component.
    pub recency_half_life_days: f32,
    /// Access count at which the frequency component saturates at 1.0.
    pub frequency_saturation: u32,
    /// Minimum cosine for a memory to be a search candidate on semantic similarity alone.
    pub min_semantic_similarity: f32,
    /// Length of titles derived from content.
    pub derived_title_chars: usize,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            policy: StorePolicy::default(),
            near_duplicate_jaccard: 0.8,
            embedding_duplicate_cosine: 0.92,
            embedding_duplicate_min_jaccard: 0.5,
            duplicate_importance_bump: 0.05,
            consolidation_jaccard: 0.6,
            consolidation_containment: 0.9,
            search_weights: RankWeights::SEARCH,
            context_weights: RankWeights::CONTEXT,
            recency_half_life_days: 30.0,
            frequency_saturation: 50,
            min_semantic_similarity: 0.25,
            derived_title_chars: 80,
        }
    }
}
