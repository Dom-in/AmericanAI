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
use crate::policy::{
    Candidate, RejectReason, StoreDecision, find_secret, find_secret_in_tags, redact_probable,
    should_store_with,
};
use crate::store::{Filter, Store};
use crate::text;
use aai_core::EventBus;
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod dedup;

use dedup::Merge;
mod edit;
mod index;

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
    ///    [`MemoryError::Rejected`]. A value that is only probably secret is
    ///    stored as `[redacted]`.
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
        check_tags(&tags)?;
        let title = redact_probable(&title);
        let content = redact_probable(&content);
        let source = redact_source(source);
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
            return Err(MemoryError::Rejected(RejectReason::ContainsSecret(
                what.to_string(),
            )));
        }
    }
    Ok(())
}

/// Tags must be free of credentials, like everything else that is stored.
pub(crate) fn check_tags(tags: &[String]) -> MemoryResult<()> {
    match find_secret_in_tags(tags) {
        Some(what) => Err(MemoryError::Rejected(RejectReason::ContainsSecret(
            what.to_string(),
        ))),
        None => Ok(()),
    }
}

pub(crate) fn redact_source(mut source: Source) -> Source {
    source.reference = redact_probable(&source.reference);
    source.quote = source.quote.map(|q| redact_probable(&q));
    source
}
