//! AmericanAI long-term memory and knowledge.
//!
//! An AI employee's knowledge belongs to AmericanAI, not to the model that
//! happened to produce it. This crate stores that knowledge so that the same
//! employee - or a different model taking over its work - can retrieve exactly
//! what is relevant to a task instead of relearning it.
//!
//! # Principles
//!
//! * **Nothing is stored blindly.** [`MemoryService::remember`] refuses
//!   trivial, chatty or oversized content and anything that looks like a
//!   credential ([`policy`]), and de-duplicates against what is already known.
//! * **Scopes isolate.** Every memory lives in one [`Scope`]; retrieval only
//!   ever looks at the scopes a query names.
//! * **Provenance is preserved.** Every memory carries its [`Source`], and
//!   merges accumulate sources rather than dropping them.
//! * **Provider independent.** No model is called from here. Embeddings and
//!   summaries are supplied by the application through the [`Embedder`] and
//!   [`Summariser`] traits; deterministic local defaults make everything work
//!   (and testable) with no model at all.
//! * **Users can delete.** [`MemoryService::forget`] removes a memory from the
//!   table, the keyword index, the vector store and the version history.
//!
//! # Layout
//!
//! | module      | responsibility |
//! |-------------|----------------|
//! | `model`     | `Memory`, `Scope`, `Kind`, `Source` and friends |
//! | `policy`    | what may be stored; secret detection |
//! | `service`   | remember / update / supersede / forget / list / reindex |
//! | `search`    | hybrid ranked search with score breakdown |
//! | `context`   | budgeted context assembly with citations |
//! | `maintain`  | expiry, importance decay, consolidation, `Summariser` |
//! | `transfer`  | versioned JSON export / import |
//! | `lessons`   | lessons from reviewed work: provenance, counts, cap, per-employee switch |
//! | `knowledge` | the Knowledge Base: owner documents, who may read them, passage search |
//! | `embed`     | `Embedder`, `HashingEmbedder`, cosine, BLOB codec |
//! | `store`     | all SQL (private) |
//!
//! Schema: `aai-storage/migrations/0008_memory.sql` (tables `memories`,
//! `memory_versions`, `memory_vectors` and the FTS5 table `memories_fts`);
//! lessons add `0025_learning.sql`, the Knowledge Base `0119_knowledge.sql`.

mod config;
mod context;
pub mod embed;
mod error;
pub mod knowledge;
mod lessons;
mod maintain;
mod model;
pub mod policy;
mod search;
mod service;
mod store;
pub mod text;
mod transfer;

pub use config::{MemoryConfig, RankWeights};
pub use context::{ContextItem, ContextPack, ContextReason, ContextRequest};
pub use embed::{Embedder, HashingEmbedder};
pub use error::{MemoryError, MemoryResult};
pub use lessons::{
    Lesson, LessonOccurrence, LessonOutcome, LessonRecord, LessonReviewer, LessonSignal, NewLesson,
    RankedLesson,
};
pub use maintain::{
    ConsolidatedCluster, ConsolidationReport, DecayPolicy, DeterministicSummariser, Summariser,
    merge_texts,
};
pub use model::{
    Kind, ListFilter, Memory, MemoryCursor, MemoryId, MemoryPatch, MemoryVersion, NewMemory, Page,
    Scope, Source, SourceKind, normalise_tags,
};
pub use policy::{
    Candidate, RejectReason, StoreDecision, StorePolicy, find_secret, should_store,
    should_store_with,
};
pub use search::{Query, ScoreBreakdown, SearchHit, SearchResults, SemanticStatus};
pub use service::{MemoryService, ReindexReport, RememberOutcome};
pub use transfer::{
    EXPORT_FORMAT, EXPORT_VERSION, ExportDocument, ExportedMemory, ImportReport, RejectedImport,
};
