//! Upkeep: expiry, importance decay and consolidation.

use crate::error::{MemoryError, MemoryResult};
use crate::model::{Kind, Memory, MemoryId, Scope, normalise_tags};
use crate::service::{MemoryService, add_source, now, version_of};
use crate::store::Filter;
use crate::text;
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Memories read per batch by [`MemoryService::decay_unused`].
const DECAY_BATCH: u32 = 500;

/// Writes one text that preserves the knowledge of several overlapping texts.
///
/// The application implements this with a model (through the gateway). The
/// memory crate never calls a model itself; without an implementation it uses
/// [`DeterministicSummariser`].
#[async_trait]
pub trait Summariser: Send + Sync {
    /// `texts` holds at least two items, the most important first. The result
    /// replaces the content of the first item's memory and must not be empty.
    async fn summarise(&self, texts: &[String]) -> MemoryResult<String>;
}

/// Model-free summariser: keeps the first (most important) text verbatim and
/// appends every sentence of the other texts that states something the result
/// does not already say. See [`merge_texts`].
#[derive(Debug, Clone, Copy, Default)]
pub struct DeterministicSummariser;

#[async_trait]
impl Summariser for DeterministicSummariser {
    async fn summarise(&self, texts: &[String]) -> MemoryResult<String> {
        Ok(merge_texts(texts))
    }
}

/// Deterministically merge overlapping texts.
///
/// The first text is kept as is. Each sentence of the later texts is appended
/// (on its own line, in order) when it is distinct: fewer than 85% of its
/// meaningful words already occur in the accumulated result, or it contains a
/// number the result does not (so "retries 3 times" and "retries 5 times" are
/// both kept rather than one silently winning).
pub fn merge_texts(texts: &[String]) -> String {
    merge_texts_at(texts, 0.85)
}

/// [`merge_texts`] with an explicit redundancy threshold: a sentence is
/// dropped when at least this fraction of its words is already present. At
/// `1.0` only sentences that add no word at all are dropped (lossless).
pub(crate) fn merge_texts_at(texts: &[String], redundancy: f32) -> String {
    let Some(first) = texts.first() else {
        return String::new();
    };
    let mut out = first.trim().to_string();
    let mut known: BTreeSet<String> = text::token_set(&out);
    for other in &texts[1..] {
        for sentence in text::sentences(other) {
            let tokens = text::token_set(&sentence);
            if tokens.is_empty() {
                continue;
            }
            let new_number = tokens
                .iter()
                .any(|t| t.chars().any(|c| c.is_ascii_digit()) && !known.contains(t));
            if text::containment(&tokens, &known) >= redundancy && !new_number {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&sentence);
            known.extend(tokens);
        }
    }
    out
}

/// How importance fades for memories nobody has ever retrieved.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DecayPolicy {
    /// No decay during the first days of a memory's life.
    pub grace_days: f32,
    /// Importance halves every this many days after the grace period.
    pub half_life_days: f32,
    /// Importance never decays below this.
    pub floor: f32,
}

impl Default for DecayPolicy {
    fn default() -> Self {
        Self {
            grace_days: 14.0,
            half_life_days: 60.0,
            floor: 0.05,
        }
    }
}

/// One group of memories merged by [`MemoryService::consolidate`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConsolidatedCluster {
    /// The memory that now holds the merged knowledge and all sources.
    pub kept: Memory,
    /// Memories folded into `kept`. They are superseded by it, not deleted.
    pub absorbed: Vec<MemoryId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConsolidationReport {
    /// Live memories looked at.
    pub examined: usize,
    pub clusters: Vec<ConsolidatedCluster>,
}

impl ConsolidationReport {
    pub fn absorbed_count(&self) -> usize {
        self.clusters.iter().map(|c| c.absorbed.len()).sum()
    }
}

impl MemoryService {
    /// Permanently delete every memory whose `expires_at` is at or before
    /// `now` (in all scopes). Until this runs, expired memories are merely
    /// hidden from retrieval. Returns how many were deleted.
    pub async fn expire_due(&self, now: DateTime<Utc>) -> MemoryResult<u64> {
        Ok(self.store.delete_expired(now).await?)
    }

    /// Lower the importance of live memories that have never been retrieved.
    ///
    /// Decay is exponential in the time elapsed since the end of the grace
    /// period (or since the previous decay run), so running this daily or
    /// monthly yields the same importance. Instructions are exempt, and a
    /// memory stops decaying for good once it has been accessed. Returns how
    /// many memories changed.
    pub async fn decay_unused(&self, now: DateTime<Utc>, policy: DecayPolicy) -> MemoryResult<u64> {
        if !(policy.half_life_days.is_finite() && policy.half_life_days > 0.0)
            || !(policy.grace_days.is_finite() && policy.grace_days >= 0.0)
            || !(0.0..=1.0).contains(&policy.floor)
        {
            return Err(MemoryError::Invalid(
                "decay policy needs half_life_days > 0, grace_days >= 0, floor in 0..=1".into(),
            ));
        }
        let grace = TimeDelta::seconds((f64::from(policy.grace_days) * 86_400.0) as i64);
        let mut changed = 0;
        // In batches by `seq`, so a large store is never loaded at once.
        let mut after_seq = 0;
        loop {
            let (batch, last) = self
                .store
                .decay_candidates(now - grace, after_seq, DECAY_BATCH)
                .await?;
            for (id, importance, created_at, decayed_at) in batch {
                let from = decayed_at.map_or(created_at + grace, |d| d.max(created_at + grace));
                let days = (now - from).num_seconds() as f32 / 86_400.0;
                if days <= 0.0 || importance <= policy.floor {
                    continue;
                }
                let decayed =
                    (importance * 0.5f32.powf(days / policy.half_life_days)).max(policy.floor);
                if decayed < importance {
                    self.store.set_decayed(id, decayed, now).await?;
                    changed += 1;
                }
            }
            match last {
                Some(seq) => after_seq = seq,
                None => break,
            }
        }
        Ok(changed)
    }

    /// Merge clusters of near-duplicate or overlapping memories of one scope.
    ///
    /// Two live memories of the same kind belong to one cluster when their
    /// token-set Jaccard similarity reaches `consolidation_jaccard`, or when
    /// the smaller one's words are (almost) all contained in the larger one;
    /// clusters are the transitive closure. Per cluster, the member with the
    /// highest importance (ties: oldest, then lowest id) is kept. Its content
    /// becomes the [`Summariser`]'s output for the members' contents; it
    /// receives every member's sources and tags and the highest importance and
    /// confidence; its previous content goes to its version history. The other
    /// members are marked superseded by it, so nothing is lost and the merge
    /// can be audited (`purge_superseded` removes them for good).
    pub async fn consolidate(&self, scope: Scope) -> MemoryResult<ConsolidationReport> {
        let now = now();
        let scopes = [scope];
        let filter = Filter {
            scopes: &scopes,
            kinds: &[],
            tags: &[],
            include_superseded: false,
            include_expired: false,
            now,
        };
        let memories = self.store.all(&filter).await?;
        let mut report = ConsolidationReport {
            examined: memories.len(),
            clusters: Vec::new(),
        };

        let mut by_kind: BTreeMap<&'static str, Vec<Memory>> = BTreeMap::new();
        // Lessons are de-duplicated when recorded and carry a per-memory
        // review count; consolidating them would orphan those counts.
        for m in memories.into_iter().filter(|m| !m.kind.is_reserved()) {
            by_kind.entry(kind_key(m.kind)).or_default().push(m);
        }
        for group in by_kind.into_values() {
            for mut cluster in self.clusters(group) {
                cluster.sort_by(|a, b| {
                    b.importance
                        .total_cmp(&a.importance)
                        .then(a.created_at.cmp(&b.created_at))
                        .then(a.id.cmp(&b.id))
                });
                let texts: Vec<String> = cluster.iter().map(|m| m.content.clone()).collect();
                let summary = self.summariser.summarise(&texts).await?.trim().to_string();
                let mut members = cluster.into_iter();
                let Some(mut kept) = members.next() else {
                    continue;
                };
                self.check_policy(&kept.title, &summary).map_err(|e| {
                    MemoryError::Summarise(format!("summary of cluster {} unusable: {e}", kept.id))
                })?;
                let prior = version_of(&kept, now);
                let mut absorbed = Vec::new();
                let mut tags = kept.tags.clone();
                let mut expires = kept.expires_at;
                for other in members {
                    for s in other.all_sources() {
                        add_source(&mut kept, s);
                    }
                    tags.extend(other.tags.iter().cloned());
                    kept.importance = kept.importance.max(other.importance);
                    kept.confidence = kept.confidence.max(other.confidence);
                    expires = match (expires, other.expires_at) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        _ => None,
                    };
                    absorbed.push(other.id);
                }
                kept.tags = normalise_tags(tags);
                kept.expires_at = expires;
                kept.content = summary;
                kept.version += 1;
                kept.updated_at = now;
                self.store.update(&kept, Some(&prior)).await?;
                self.refresh_vector(&kept, now).await?;
                for id in &absorbed {
                    self.store.set_superseded(*id, Some(kept.id)).await?;
                }
                report.clusters.push(ConsolidatedCluster { kept, absorbed });
            }
        }
        Ok(report)
    }

    /// Permanently delete the superseded memories of a scope (for example the
    /// ones absorbed by consolidation, once reviewed). Returns how many.
    pub async fn purge_superseded(&self, scope: Scope) -> MemoryResult<u64> {
        Ok(self.store.delete_superseded(scope).await?)
    }

    /// Group memories (all of one kind) into clusters of two or more by
    /// similarity, using union-find. Quadratic in the group size, which is
    /// fine for the per-scope, per-kind groups this runs on.
    fn clusters(&self, group: Vec<Memory>) -> Vec<Vec<Memory>> {
        let sets: Vec<BTreeSet<String>> =
            group.iter().map(|m| text::token_set(&m.content)).collect();
        let mut parent: Vec<usize> = (0..group.len()).collect();
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                let (small, large) = if sets[i].len() <= sets[j].len() {
                    (&sets[i], &sets[j])
                } else {
                    (&sets[j], &sets[i])
                };
                let similar = text::jaccard(small, large) >= self.config.consolidation_jaccard
                    || (small.len() >= 4
                        && text::containment(small, large)
                            >= self.config.consolidation_containment);
                if similar {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                    if a != b {
                        parent[a.max(b)] = a.min(b);
                    }
                }
            }
        }
        let mut grouped: BTreeMap<usize, Vec<Memory>> = BTreeMap::new();
        for (i, m) in group.into_iter().enumerate() {
            let root = find(&mut parent, i);
            grouped.entry(root).or_default().push(m);
        }
        grouped.into_values().filter(|c| c.len() > 1).collect()
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn kind_key(kind: Kind) -> &'static str {
    kind.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_first_text_and_appends_only_distinct_sentences() {
        let merged = merge_texts(&[
            "The API retries failed requests 3 times.".to_string(),
            "The API retries failed requests 3 times. Retries use exponential backoff starting at 200ms.".to_string(),
            "the api retries failed requests 3 times".to_string(),
        ]);
        assert_eq!(
            merged,
            "The API retries failed requests 3 times.\nRetries use exponential backoff starting at 200ms."
        );
    }

    #[test]
    fn merge_keeps_conflicting_numbers() {
        let merged = merge_texts(&[
            "The worker pool is limited to 8 concurrent jobs per tenant.".to_string(),
            "The worker pool is limited to 16 concurrent jobs per tenant.".to_string(),
        ]);
        assert!(
            merged.contains(" 8 ") && merged.contains(" 16 "),
            "{merged}"
        );
    }

    #[test]
    fn merge_of_nothing_is_empty() {
        assert_eq!(merge_texts(&[]), "");
    }
}
