//! The memory data model: what a memory is, where it lives (scope), what sort
//! of knowledge it is (kind) and where it came from (source).

use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Identifier of a memory. UUIDv7, like every other entity id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemoryId(pub Uuid);

impl MemoryId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for MemoryId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for MemoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for MemoryId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// Who a memory belongs to. A memory lives in exactly one scope and is only
/// ever retrieved by queries that name that scope explicitly - this is what
/// keeps one employee's private notes out of another employee's context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "level", content = "id", rename_all = "snake_case")]
pub enum Scope {
    /// Private to one employee: personal working notes, learned skills.
    Employee(EmployeeId),
    /// Shared by a department.
    Department(DepartmentId),
    /// Company knowledge: conventions, architecture, decisions.
    Company(CompanyId),
    /// Knowledge about one project.
    Project(ProjectId),
    /// Working memory of one task.
    Task(TaskId),
    /// Organisation-wide shared knowledge, visible to everyone in the company.
    Shared(CompanyId),
}

impl Scope {
    /// Stable storage name of the scope level.
    pub fn level(&self) -> &'static str {
        match self {
            Self::Employee(_) => "employee",
            Self::Department(_) => "department",
            Self::Company(_) => "company",
            Self::Project(_) => "project",
            Self::Task(_) => "task",
            Self::Shared(_) => "shared",
        }
    }

    /// The id of the owning entity, as stored.
    pub fn id_string(&self) -> String {
        match self {
            Self::Employee(i) => i.to_string(),
            Self::Department(i) => i.to_string(),
            Self::Company(i) => i.to_string(),
            Self::Project(i) => i.to_string(),
            Self::Task(i) => i.to_string(),
            Self::Shared(i) => i.to_string(),
        }
    }

    /// Rebuild a scope from its stored `(level, id)` pair.
    pub fn from_parts(level: &str, id: &str) -> Option<Self> {
        let uuid = Uuid::parse_str(id).ok()?;
        Some(match level {
            "employee" => Self::Employee(uuid.into()),
            "department" => Self::Department(uuid.into()),
            "company" => Self::Company(uuid.into()),
            "project" => Self::Project(uuid.into()),
            "task" => Self::Task(uuid.into()),
            "shared" => Self::Shared(uuid.into()),
            _ => return None,
        })
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.level(), self.id_string())
    }
}

/// What sort of knowledge a memory holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Decision,
    Research,
    Discovery,
    Convention,
    /// A standing instruction from the user. Always included in assembled context.
    Instruction,
    KnownBug,
    Solution,
    FailedApproach,
    Skill,
    TaskOutcome,
    Architecture,
    Documentation,
    Fact,
    /// A lesson learned from the review of an employee's work (sent back,
    /// accepted, failed repeatedly). Reserved: written only through
    /// [`crate::MemoryService::record_lesson`] on behalf of a reviewer or the
    /// system, never through [`crate::MemoryService::remember`], so an
    /// employee cannot author its own lessons.
    Lesson,
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Decision,
        Kind::Research,
        Kind::Discovery,
        Kind::Convention,
        Kind::Instruction,
        Kind::KnownBug,
        Kind::Solution,
        Kind::FailedApproach,
        Kind::Skill,
        Kind::TaskOutcome,
        Kind::Architecture,
        Kind::Documentation,
        Kind::Fact,
        Kind::Lesson,
    ];

    /// Stable storage / display name (identical to the serde name).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Research => "research",
            Self::Discovery => "discovery",
            Self::Convention => "convention",
            Self::Instruction => "instruction",
            Self::KnownBug => "known_bug",
            Self::Solution => "solution",
            Self::FailedApproach => "failed_approach",
            Self::Skill => "skill",
            Self::TaskOutcome => "task_outcome",
            Self::Architecture => "architecture",
            Self::Documentation => "documentation",
            Self::Fact => "fact",
            Self::Lesson => "lesson",
        }
    }

    /// Kinds that the generic write paths ([`crate::MemoryService::remember`]
    /// and kind changes through [`crate::MemoryService::update`]) refuse.
    pub fn is_reserved(&self) -> bool {
        matches!(self, Self::Lesson)
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The sort of place a memory came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Task,
    Run,
    Message,
    Document,
    Url,
    User,
}

impl SourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Run => "run",
            Self::Message => "message",
            Self::Document => "document",
            Self::Url => "url",
            Self::User => "user",
        }
    }
}

/// Provenance. Every memory records where it came from, and the provenance of
/// everything merged into it, so a claim can always be traced and re-checked.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub kind: SourceKind,
    /// Identifier of the origin: a task/run/message id, a document path, a URL,
    /// or a description of the user action.
    pub reference: String,
    /// The exact words the memory was derived from, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

impl Source {
    pub fn new(kind: SourceKind, reference: impl Into<String>) -> Self {
        Self {
            kind,
            reference: reference.into(),
            quote: None,
        }
    }

    pub fn with_quote(mut self, quote: impl Into<String>) -> Self {
        self.quote = Some(quote.into());
        self
    }

    pub fn task(id: TaskId) -> Self {
        Self::new(SourceKind::Task, id.to_string())
    }

    pub fn run(id: aai_core::id::RunId) -> Self {
        Self::new(SourceKind::Run, id.to_string())
    }

    pub fn message(id: aai_core::id::MessageId) -> Self {
        Self::new(SourceKind::Message, id.to_string())
    }

    pub fn document(path: impl Into<String>) -> Self {
        Self::new(SourceKind::Document, path)
    }

    pub fn url(url: impl Into<String>) -> Self {
        Self::new(SourceKind::Url, url)
    }

    pub fn user(reference: impl Into<String>) -> Self {
        Self::new(SourceKind::User, reference)
    }

    /// Short citation used in rendered prompt blocks, e.g. `task 0192...`.
    pub fn citation(&self) -> String {
        format!("{} {}", self.kind.as_str(), self.reference)
    }
}

/// A stored piece of knowledge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub id: MemoryId,
    pub scope: Scope,
    pub kind: Kind,
    pub title: String,
    pub content: String,
    /// Lowercase, de-duplicated, sorted.
    pub tags: Vec<String>,
    /// 0.0 - 1.0. How much this matters; raised when re-learned, decayed when never used.
    pub importance: f32,
    /// 0.0 - 1.0. How sure the author was that this is true.
    pub confidence: f32,
    /// Where the memory originally came from.
    pub source: Source,
    /// Provenance of duplicates and merged memories folded into this one.
    #[serde(default)]
    pub additional_sources: Vec<Source>,
    pub created_by: Option<EmployeeId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_accessed_at: Option<DateTime<Utc>>,
    pub access_count: u64,
    pub expires_at: Option<DateTime<Utc>>,
    /// Set when a newer memory replaced this one. Superseded memories are kept
    /// for audit but excluded from retrieval by default.
    pub superseded_by: Option<MemoryId>,
    /// Starts at 1 and increases with every content edit.
    pub version: u32,
}

impl Memory {
    /// Every source that contributed to this memory, primary first.
    pub fn all_sources(&self) -> impl Iterator<Item = &Source> {
        std::iter::once(&self.source).chain(self.additional_sources.iter())
    }

    pub fn is_expired_at(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|t| t <= now)
    }
}

/// Input to [`crate::MemoryService::remember`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewMemory {
    pub scope: Scope,
    pub kind: Kind,
    /// May be empty: a title is then derived from the first line of the content.
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub importance: f32,
    pub confidence: f32,
    pub source: Source,
    pub created_by: Option<EmployeeId>,
    pub expires_at: Option<DateTime<Utc>>,
}

impl NewMemory {
    /// A memory with default importance (0.5) and confidence (0.8), no tags and no expiry.
    pub fn new(scope: Scope, kind: Kind, content: impl Into<String>, source: Source) -> Self {
        Self {
            scope,
            kind,
            title: String::new(),
            content: content.into(),
            tags: Vec::new(),
            importance: 0.5,
            confidence: 0.8,
            source,
            created_by: None,
            expires_at: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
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

    pub fn importance(mut self, importance: f32) -> Self {
        self.importance = importance;
        self
    }

    pub fn confidence(mut self, confidence: f32) -> Self {
        self.confidence = confidence;
        self
    }

    pub fn created_by(mut self, employee: EmployeeId) -> Self {
        self.created_by = Some(employee);
        self
    }

    pub fn expires_at(mut self, at: DateTime<Utc>) -> Self {
        self.expires_at = Some(at);
        self
    }
}

/// A partial edit. `None` leaves a field unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryPatch {
    pub kind: Option<Kind>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub tags: Option<Vec<String>>,
    pub importance: Option<f32>,
    pub confidence: Option<f32>,
    /// `Some(None)` clears the expiry, `Some(Some(t))` sets it.
    pub expires_at: Option<Option<DateTime<Utc>>>,
}

/// A prior version of a memory, kept when it was edited or merged into.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryVersion {
    pub version: u32,
    pub kind: Kind,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub importance: f32,
    pub confidence: f32,
    /// When this version became the current one.
    pub valid_from: DateTime<Utc>,
    /// When it was replaced by the next version.
    pub replaced_at: DateTime<Utc>,
}

/// Filter for the inspection UI listing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListFilter {
    /// Empty means every scope (an administrative view; never use it to build model context).
    pub scopes: Vec<Scope>,
    /// Empty means every kind.
    pub kinds: Vec<Kind>,
    /// A memory must carry all of these tags.
    pub tags: Vec<String>,
    pub include_superseded: bool,
    pub include_expired: bool,
    /// Rows to skip. Kept for compatibility: SQLite still reads every
    /// skipped row, so deep pages get slower. Prefer `after`.
    pub offset: u32,
    /// 1 - 500.
    pub limit: u32,
    /// Continue after the previous page ([`Page::next`]); keyset paging that
    /// costs the same at any depth. Any `offset` is applied after it.
    #[serde(default)]
    pub after: Option<MemoryCursor>,
}

/// Where the next page of a listing starts. Opaque: take it from
/// [`Page::next`] and hand it back in [`ListFilter::after`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemoryCursor(pub(crate) i64);

impl Default for ListFilter {
    fn default() -> Self {
        Self {
            scopes: Vec::new(),
            kinds: Vec::new(),
            tags: Vec::new(),
            include_superseded: false,
            include_expired: false,
            offset: 0,
            limit: 50,
            after: None,
        }
    }
}

/// One page of a listing, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<Memory>,
    /// Number of memories matching the filter across all pages.
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
    /// Pass as [`ListFilter::after`] for the next page; `None` when this
    /// page is the last.
    #[serde(default)]
    pub next: Option<MemoryCursor>,
}

/// Lowercase, trim, drop empties, de-duplicate and sort tags.
pub fn normalise_tags<I, S>(tags: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out: Vec<String> = tags
        .into_iter()
        .map(|t| t.as_ref().trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_roundtrips_through_storage_parts() {
        let scopes = [
            Scope::Employee(EmployeeId::new()),
            Scope::Department(DepartmentId::new()),
            Scope::Company(CompanyId::new()),
            Scope::Project(ProjectId::new()),
            Scope::Task(TaskId::new()),
            Scope::Shared(CompanyId::new()),
        ];
        for s in scopes {
            assert_eq!(Scope::from_parts(s.level(), &s.id_string()), Some(s));
        }
        assert_eq!(
            Scope::from_parts("galaxy", &Uuid::now_v7().to_string()),
            None
        );
    }

    #[test]
    fn company_and_shared_scopes_are_distinct() {
        let c = CompanyId::new();
        assert_ne!(Scope::Company(c), Scope::Shared(c));
        assert_ne!(Scope::Company(c).level(), Scope::Shared(c).level());
    }

    #[test]
    fn kind_names_match_serde() {
        for k in Kind::ALL {
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
            assert_eq!(Kind::parse(k.as_str()), Some(k));
        }
    }

    #[test]
    fn tags_are_normalised() {
        assert_eq!(
            normalise_tags([" Rust ", "db", "rust", ""]),
            vec!["db".to_string(), "rust".to_string()]
        );
    }
}
