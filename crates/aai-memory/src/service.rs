//! [`MemoryService`]: storing, editing, superseding, forgetting and listing
//! memories. Retrieval lives in `search.rs` and `context.rs`, upkeep in
//! `maintain.rs`, export/import in `transfer.rs`; all are methods on the same
//! service type.

use crate::config::MemoryConfig;
use crate::embed::{Embedder, HashingEmbedder, cosine, embed_checked};
use crate::error::{MemoryError, MemoryResult};
use crate::maintain::{DeterministicSummariser, Summariser, merge_texts_at};
use crate::model::{
    ListFilter, Memory, MemoryCursor, MemoryId, MemoryPatch, MemoryVersion, NewMemory, Page, Scope,
    Source, normalise_tags,
};
use crate::policy::{Candidate, StoreDecision, find_secret, should_store_with};
use crate::store::{Filter, Store};
use crate::text;
use aai_core::EventBus;
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What [`MemoryService::remember`] did with a candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RememberOutcome {
    /// Nothing like it was known: a new memory was stored.
    Created { memory: Memory },
    /// The same knowledge was already stored in this scope. Nothing new was
    /// stored; the existing memory gained importance, an access and the new source.
    Duplicate { existing: Memory },
    /// A near-duplicate existed and the candidate added information: the
    /// existing memory was extended (its prior version is in its history).
    Merged { memory: Memory },
}

impl RememberOutcome {
    /// The memory that now holds the knowledge, whichever way it got there.
    pub fn memory(&self) -> &Memory {
        match self {
            Self::Created { memory } | Self::Merged { memory } => memory,
            Self::Duplicate { existing } => existing,
        }
    }

    pub fn is_created(&self) -> bool {
        matches!(self, Self::Created { .. })
    }
}

/// How a candidate relates to an existing memory.
pub(crate) enum DuplicateMatch {
    /// Same knowledge; the candidate adds nothing.
    Same(Memory),
    /// Near-duplicate, and the candidate contains words the existing one lacks.
    Extends(Memory),
}

/// Long-term memory of the AI organisation.
///
/// Cheap to clone; all clones share the database pool, embedder and summariser.
#[derive(Clone)]
pub struct MemoryService {
    pub(crate) store: Store,
    events: Option<EventBus>,
    pub(crate) embedder: Option<Arc<dyn Embedder>>,
    pub(crate) summariser: Arc<dyn Summariser>,
    pub(crate) config: Arc<MemoryConfig>,
}

impl MemoryService {
    /// A service with the default configuration, the local [`HashingEmbedder`]
    /// (so hybrid search works with no model) and the deterministic summariser.
    pub fn new(db: &Db) -> Self {
        Self {
            store: Store::new(db.pool().clone()),
            events: None,
            embedder: Some(Arc::new(HashingEmbedder::default())),
            summariser: Arc::new(DeterministicSummariser),
            config: Arc::new(MemoryConfig::default()),
        }
    }

    /// Attach the event bus. No memory events are published yet because
    /// `aai_core::EventKind` has no memory variants; the bus is held so that
    /// adding them later does not change this crate's construction API.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Use a different embedder (a provider or local model). Existing vectors
    /// from other embedders are ignored until [`MemoryService::reindex`] runs.
    pub fn with_embedder(mut self, embedder: Arc<dyn Embedder>) -> Self {
        self.embedder = Some(embedder);
        self
    }

    /// Keyword-only operation: no vectors are computed, stored or compared.
    pub fn without_embedder(mut self) -> Self {
        self.embedder = None;
        self
    }

    /// Use a model-backed summariser for consolidation.
    pub fn with_summariser(mut self, summariser: Arc<dyn Summariser>) -> Self {
        self.summariser = summariser;
        self
    }

    pub fn with_config(mut self, config: MemoryConfig) -> Self {
        self.config = Arc::new(config);
        self
    }

    pub fn config(&self) -> &MemoryConfig {
        &self.config
    }

    pub fn event_bus(&self) -> Option<&EventBus> {
        self.events.as_ref()
    }

    /// Id of the active embedder, if any.
    pub fn embedder_id(&self) -> Option<&str> {
        self.embedder.as_deref().map(Embedder::id)
    }

    /// Store a piece of knowledge unless it is already known.
    ///
    /// 1. The storage policy runs first: empty, trivial, chatty or oversized
    ///    content and anything resembling a credential is refused with
    ///    [`MemoryError::Rejected`].
    /// 2. The candidate is compared with the live memories of the same scope
    ///    and kind: exactly (hash of the normalised content) and approximately
    ///    (token-set Jaccard, plus embedding cosine when vectors exist).
    /// 3. A duplicate strengthens the existing memory instead of being stored;
    ///    a near-duplicate carrying new information is merged into it.
    ///
    /// Reserved kinds ([`crate::Kind::is_reserved`], i.e. lessons) are refused
    /// with [`MemoryError::Invalid`]: they have their own write path
    /// ([`MemoryService::record_lesson`]) that the application calls on behalf
    /// of a reviewer, so content an employee stores can never become a lesson.
    pub async fn remember(&self, new: NewMemory) -> MemoryResult<RememberOutcome> {
        if new.kind.is_reserved() {
            return Err(MemoryError::Invalid(format!(
                "{} memories cannot be stored directly: they are recorded from reviews of an employee's work",
                new.kind
            )));
        }
        self.remember_unchecked(new).await
    }

    /// [`MemoryService::remember`] without the reserved-kind check.
    pub(crate) async fn remember_unchecked(&self, new: NewMemory) -> MemoryResult<RememberOutcome> {
        let now = now();
        let NewMemory {
            scope,
            kind,
            title,
            content,
            tags,
            importance,
            confidence,
            source,
            created_by,
            expires_at,
        } = new;
        let content = content.trim().to_string();
        let title = self.resolve_title(&title, &content);
        self.check_policy(&title, &content)?;
        check_unit("importance", importance)?;
        check_unit("confidence", confidence)?;
        check_source(&source)?;
        let tags = normalise_tags(tags);

        let vector = self.embed_text(&embedding_text(&title, &content)).await;
        let candidate = Memory {
            id: MemoryId::new(),
            scope,
            kind,
            title,
            content,
            tags,
            importance,
            confidence,
            source,
            additional_sources: Vec::new(),
            created_by,
            created_at: now,
            updated_at: now,
            last_accessed_at: None,
            access_count: 0,
            expires_at,
            superseded_by: None,
            version: 1,
        };

        match self
            .find_duplicate(&candidate, vector.as_deref(), now)
            .await?
        {
            Some(DuplicateMatch::Same(existing)) => {
                let existing = self.strengthen(existing, &candidate, now).await?;
                Ok(RememberOutcome::Duplicate { existing })
            }
            Some(DuplicateMatch::Extends(existing)) => {
                match self.merge_into(existing, &candidate, now).await? {
                    Merge::Merged(memory) => Ok(RememberOutcome::Merged { memory }),
                    Merge::TooLarge(existing) => Ok(RememberOutcome::Duplicate { existing }),
                }
            }
            None => {
                self.store.insert(&candidate).await?;
                if let (Some(embedder), Some(v)) = (&self.embedder, vector) {
                    let hash =
                        text::content_hash(&embedding_text(&candidate.title, &candidate.content));
                    self.store
                        .upsert_vector(candidate.id, embedder.id(), &v, &hash, now)
                        .await?;
                }
                Ok(RememberOutcome::Created { memory: candidate })
            }
        }
    }

    /// Edit a memory. Any change to kind, title, content, tags, importance or
    /// confidence saves the previous state to the version history and bumps
    /// `version`; changing only the expiry does not.
    pub async fn update(&self, id: MemoryId, patch: MemoryPatch) -> MemoryResult<Memory> {
        let now = now();
        let mut m = self.require(id).await?;
        let before = m.clone();
        if let Some(kind) = patch.kind {
            if kind != m.kind && (kind.is_reserved() || m.kind.is_reserved()) {
                return Err(MemoryError::Invalid(format!(
                    "a memory cannot be changed to or from the reserved kind {}",
                    if kind.is_reserved() { kind } else { m.kind }
                )));
            }
            m.kind = kind;
        }
        if let Some(content) = patch.content {
            m.content = content.trim().to_string();
        }
        if let Some(title) = patch.title {
            m.title = self.resolve_title(&title, &m.content);
        }
        if let Some(tags) = patch.tags {
            m.tags = normalise_tags(tags);
        }
        if let Some(importance) = patch.importance {
            check_unit("importance", importance)?;
            m.importance = importance;
        }
        if let Some(confidence) = patch.confidence {
            check_unit("confidence", confidence)?;
            m.confidence = confidence;
        }
        if let Some(expires_at) = patch.expires_at {
            m.expires_at = expires_at;
        }
        if m == before {
            return Ok(m);
        }
        self.check_policy(&m.title, &m.content)?;
        let versioned = m.kind != before.kind
            || m.title != before.title
            || m.content != before.content
            || m.tags != before.tags
            || m.importance != before.importance
            || m.confidence != before.confidence;
        if versioned {
            m.version = before.version + 1;
            m.updated_at = now;
            self.store
                .update(&m, Some(&version_of(&before, now)))
                .await?;
        } else {
            self.store.update(&m, None).await?;
        }
        if m.title != before.title || m.content != before.content {
            self.refresh_vector(&m, now).await?;
        }
        Ok(m)
    }

    /// Mark `old` as replaced by `new`. `old` is kept (with its history) but is
    /// excluded from retrieval unless a query asks for superseded memories.
    /// Returns the updated `old`.
    pub async fn supersede(&self, old: MemoryId, new: MemoryId) -> MemoryResult<Memory> {
        if old == new {
            return Err(MemoryError::Invalid(
                "a memory cannot supersede itself".into(),
            ));
        }
        let mut old_memory = self.require(old).await?;
        let new_memory = self.require(new).await?;
        // Refuse cycles: following the chain from `new` must not lead back to `old`.
        let mut cursor = new_memory.superseded_by;
        let mut steps = 0;
        while let Some(next) = cursor {
            if next == old {
                return Err(MemoryError::Conflict(format!(
                    "{new} is already superseded (transitively) by {old}"
                )));
            }
            steps += 1;
            if steps > 1000 {
                return Err(MemoryError::Conflict(
                    "supersede chain is too long or cyclic".into(),
                ));
            }
            cursor = self.store.get(next).await?.and_then(|m| m.superseded_by);
        }
        self.store.set_superseded(old, Some(new)).await?;
        old_memory.superseded_by = Some(new);
        Ok(old_memory)
    }

    /// Undo [`MemoryService::supersede`]: the memory takes part in retrieval again.
    pub async fn restore(&self, id: MemoryId) -> MemoryResult<Memory> {
        let mut m = self.require(id).await?;
        self.store.set_superseded(id, None).await?;
        m.superseded_by = None;
        Ok(m)
    }

    /// Permanently delete a memory: its row, version history, vectors and
    /// keyword index entry. Returns whether it existed. Memories it had
    /// superseded become live again (their link to it is cleared).
    pub async fn forget(&self, id: MemoryId) -> MemoryResult<bool> {
        Ok(self.store.delete(id).await?)
    }

    /// Permanently delete every memory of a scope (for example when an
    /// employee, project or company is deleted). Returns how many were removed.
    pub async fn forget_scope(&self, scope: Scope) -> MemoryResult<u64> {
        Ok(self.store.delete_scope(scope).await?)
    }

    /// Fetch a memory without recording an access (inspection, not retrieval).
    pub async fn get(&self, id: MemoryId) -> MemoryResult<Option<Memory>> {
        Ok(self.store.get(id).await?)
    }

    /// Prior versions of a memory, oldest first. The current version is the memory itself.
    pub async fn history(&self, id: MemoryId) -> MemoryResult<Vec<MemoryVersion>> {
        self.require(id).await?;
        Ok(self.store.history(id).await?)
    }

    /// Page through memories for the inspection UI, newest first. Does not record access.
    pub async fn list(&self, filter: ListFilter) -> MemoryResult<Page> {
        if filter.limit == 0 || filter.limit > 500 {
            return Err(MemoryError::Invalid(format!(
                "list limit must be 1-500, got {}",
                filter.limit
            )));
        }
        let tags = normalise_tags(&filter.tags);
        let f = Filter {
            scopes: &filter.scopes,
            kinds: &filter.kinds,
            tags: &tags,
            include_superseded: filter.include_superseded,
            include_expired: filter.include_expired,
            now: now(),
        };
        let total = self.store.count(&f).await?;
        let (items, last_seq) = self
            .store
            .list(&f, filter.after.map(|c| c.0), filter.offset, filter.limit)
            .await?;
        // A full page may have more after it; a short one is the last.
        let next = if items.len() as u32 == filter.limit {
            last_seq.map(MemoryCursor)
        } else {
            None
        };
        Ok(Page {
            items,
            total,
            offset: filter.offset,
            limit: filter.limit,
            next,
        })
    }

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

    // ----- shared internals -------------------------------------------------

    pub(crate) async fn require(&self, id: MemoryId) -> MemoryResult<Memory> {
        self.store
            .get(id)
            .await?
            .ok_or_else(|| MemoryError::NotFound(id.to_string()))
    }

    fn resolve_title(&self, title: &str, content: &str) -> String {
        let title = title.trim();
        if title.is_empty() {
            text::derive_title(content, self.config.derived_title_chars)
        } else {
            title.to_string()
        }
    }

    pub(crate) fn check_policy(&self, title: &str, content: &str) -> MemoryResult<()> {
        match should_store_with(Candidate { title, content }, &self.config.policy) {
            StoreDecision::Store => Ok(()),
            StoreDecision::Reject(reason) => Err(MemoryError::Rejected(reason)),
        }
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
    async fn merge_into(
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

enum Merge {
    Merged(Memory),
    /// Not merged; the existing memory was strengthened instead.
    TooLarge(Memory),
}

/// Result of [`MemoryService::reindex`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReindexReport {
    /// Vectors computed and stored.
    pub embedded: u64,
    /// Memories whose vector was already up to date.
    pub already_current: u64,
}

/// Current time truncated to microseconds, the precision timestamps are stored
/// with, so a memory returned from `remember` equals the one read back later.
pub(crate) fn now() -> DateTime<Utc> {
    let n = aai_core::now();
    DateTime::from_timestamp_micros(n.timestamp_micros()).unwrap_or(n)
}

/// The text a memory's vector is computed from.
pub(crate) fn embedding_text(title: &str, content: &str) -> String {
    format!("{title}\n{content}")
}

/// Snapshot of a memory's editable state, for the version history.
pub(crate) fn version_of(m: &Memory, replaced_at: DateTime<Utc>) -> MemoryVersion {
    MemoryVersion {
        version: m.version,
        kind: m.kind,
        title: m.title.clone(),
        content: m.content.clone(),
        tags: m.tags.clone(),
        importance: m.importance,
        confidence: m.confidence,
        valid_from: m.updated_at,
        replaced_at,
    }
}

/// Merge the non-content attributes of `other` into `target`: provenance and
/// tags are unioned, importance and confidence take the maximum (importance
/// plus `bump`), and the later expiry wins (no expiry beats any expiry).
pub(crate) fn absorb_metadata(target: &mut Memory, other: &Memory, bump: f32) {
    for s in other.all_sources() {
        add_source(target, s);
    }
    let mut tags = target.tags.clone();
    tags.extend(other.tags.iter().cloned());
    target.tags = normalise_tags(tags);
    target.importance = (target.importance.max(other.importance) + bump).clamp(0.0, 1.0);
    target.confidence = target.confidence.max(other.confidence);
    target.expires_at = match (target.expires_at, other.expires_at) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    };
}

pub(crate) fn add_source(target: &mut Memory, source: &Source) {
    if target.source != *source && !target.additional_sources.contains(source) {
        target.additional_sources.push(source.clone());
    }
}

pub(crate) fn check_unit(name: &str, value: f32) -> MemoryResult<()> {
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(MemoryError::Invalid(format!(
            "{name} must be between 0.0 and 1.0, got {value}"
        )))
    }
}

/// Provenance is mandatory and must itself be free of credentials.
pub(crate) fn check_source(source: &Source) -> MemoryResult<()> {
    if source.reference.trim().is_empty() {
        return Err(MemoryError::Invalid(
            "source reference must not be empty".into(),
        ));
    }
    for text in [Some(source.reference.as_str()), source.quote.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(what) = find_secret(text) {
            return Err(MemoryError::Rejected(
                crate::policy::RejectReason::ContainsSecret(what.to_string()),
            ));
        }
    }
    Ok(())
}
