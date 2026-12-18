//! AmericanAI research notebook for Researcher employees.
//!
//! Each task gets a notebook (migration 0048) in which the researcher keeps:
//!
//! - **questions** it is answering (open / answered / unresolvable);
//! - **sources** it read: URL (normalised, see [`normalise_url`]), title,
//!   publisher, type (primary / official docs / secondary / forum), a
//!   reliability note, publication and access dates, content hash and
//!   whether the link is dead. A second source with the same content hash is
//!   linked to the first as a duplicate;
//! - **quotes**: exact excerpts (at most [`model::MAX_EXCERPT_CHARS`]
//!   characters) with their location, stored as untrusted text;
//! - **claims** linked to quotes, marked fact, inference or uncertain.
//!
//! The tools ([`TOOL_IDS`]) record those, list what is missing, lint a
//! report draft's citations ([`lint::check`]) and export it as Markdown with
//! numbered citations and a sources list ([`export::export`]). The notebook a
//! call works on comes from the run's [`aai_tools::ToolContext`] (task, else
//! run), never from model arguments. All tool output is marked untrusted, so
//! the registry fences it, and stored text is defused against the fence and
//! the `<quote>` blocks the tools print.

pub mod draft;
pub mod error;
pub mod export;
pub mod lint;
pub mod model;
pub mod store;
pub mod tools;
pub mod url_norm;

pub use error::ResearchError;
pub use lint::{Finding, LintOptions, LintReport, Severity};
pub use model::{
    Claim, ClaimKind, Notebook, Question, QuestionStatus, Quote, Source, SourceStatus, SourceType,
};
pub use store::{NewSource, NotebookScope, NotebookStore, SourceOutcome};
pub use url_norm::{content_hash, normalise_url};

use aai_storage::Db;
use aai_tools::{ToolError, ToolRegistry};

/// Permission strings.
pub mod perm {
    /// Every `research.*` notebook tool (Low risk: it only writes the
    /// task's own notebook).
    pub const RESEARCH_NOTEBOOK: &str = "research.notebook";
}

/// Tool ids, in the order a Researcher uses them.
pub const TOOL_IDS: &[&str] = &[
    "research.add_question",
    "research.add_source",
    "research.add_quote",
    "research.add_claim",
    "research.list",
    "research.check",
    "research.export",
];

/// Register every notebook tool, storing notebooks in `db`.
pub fn register_research_notebook(registry: &mut ToolRegistry, db: &Db) -> Result<(), ToolError> {
    for tool in tools::all_tools(NotebookStore::new(db.pool().clone())) {
        registry.register_arc(tool)?;
    }
    Ok(())
}
