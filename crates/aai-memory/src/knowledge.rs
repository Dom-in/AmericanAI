//! The Knowledge Base: documents and notes the owner writes down for a
//! company's employees to search, read and name as their source.
//!
//! Unlike a memory, a document is the owner's: employees cannot write one,
//! nothing merges or fades it, and it has an [`Audience`].
//!
//! **Who may read** is one condition in SQL (`knowledge/store.rs`), part of
//! every search and every read an employee makes, over the organisation as it
//! is at that moment. Nothing is cached and no caller passes a decision in: a
//! [`Reader`] says only who asks. A document out of reach looks exactly like
//! one that does not exist.
//!
//! **What is stored** follows the memory policy: text with a credential in it
//! is refused, and a value that is only probably one is replaced with
//! `[redacted]`. The text is still untrusted where it reaches a model;
//! callers fence it.

mod passages;
mod sources;
mod store;

use crate::error::MemoryResult;
use crate::policy::{find_secret, find_secret_in_label, redact_probable_counted};
use crate::text;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

pub use passages::MAX_PASSAGE_CHARS;
pub use sources::{HandedOver, Source, SourceState, Sources, Work};

/// Longest document. Roughly 50,000 tokens.
pub const MAX_BODY_CHARS: usize = 200_000;
pub const MAX_TITLE_CHARS: usize = 200;
/// Documents one company can have.
pub const MAX_DOCUMENTS: usize = 500;
/// Most text one read returns; the rest is read from the next part on.
pub const MAX_READ_CHARS: usize = 12_000;
/// Most passages of one document in one search result.
const MAX_HITS_PER_DOCUMENT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DocumentId(pub Uuid);

impl fmt::Display for DocumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for DocumentId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// Which employees may read a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Audience {
    /// Everyone who works at the company, also later hires.
    Company,
    /// Whoever is in the department when they ask. `None`: the department
    /// was deleted, so nobody.
    Department { department: Option<DepartmentId> },
    /// These employees and nobody else.
    Employees { employees: Vec<EmployeeId> },
}

/// A document as the owner writes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DocumentDraft {
    pub title: String,
    pub body: String,
    /// The file the text was taken from, for showing only.
    #[serde(default)]
    pub file_name: Option<String>,
    pub audience: Audience,
}

/// A document without its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentInfo {
    pub id: DocumentId,
    pub title: String,
    pub file_name: Option<String>,
    pub audience: Audience,
    pub chars: u64,
    pub version: u32,
    /// Who saved it last.
    pub author: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Document {
    pub info: DocumentInfo,
    pub body: String,
    /// Characters in each of the parts the text is handed over in, in order.
    pub part_chars: Vec<usize>,
}

/// Why a document was not saved. An answer to show, not an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SaveRefusal {
    NoTitle,
    TitleTooLong {
        limit_chars: usize,
    },
    NoText,
    TooLong {
        chars: usize,
        limit_chars: usize,
    },
    /// Looks like a password or an access key. Names the sort, never the value.
    HoldsSecret {
        what: String,
    },
    TooMany {
        limit: usize,
    },
    /// Nobody was chosen to read it.
    NoReaders,
    /// The chosen department or an employee is not in this company (any more).
    ReaderNotFound,
    /// Someone saved or deleted the document since it was opened.
    ChangedMeanwhile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SaveOutcome {
    Saved {
        document: DocumentInfo,
        /// Values that looked like a password and were stored as `[redacted]`.
        hidden_values: usize,
    },
    Refused {
        refusal: SaveRefusal,
    },
}

/// The employee who asks, in the company the run is for. Both come from the
/// run, never from a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub company: CompanyId,
    pub employee: EmployeeId,
}

/// Which documents a person may look through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    All,
    /// Only what every employee may read.
    WholeCompanyOnly,
}

/// A passage that matched a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PassageHit {
    pub document: DocumentId,
    pub title: String,
    /// Where in the document, from 1.
    pub part: u32,
    pub parts: u32,
    pub version: u32,
    pub text: String,
    pub updated_at: DateTime<Utc>,
}

/// Some consecutive parts of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentParts {
    pub title: String,
    pub first: u32,
    pub last: u32,
    pub parts: u32,
    pub version: u32,
    pub text: String,
    pub updated_at: DateTime<Utc>,
}

/// The documents of all companies. Cheap to clone.
#[derive(Clone)]
pub struct KnowledgeBase {
    pool: SqlitePool,
}

/// A draft that passed the policy, ready to be written.
struct Checked {
    title: String,
    body: String,
    file_name: Option<String>,
    audience: Audience,
    author: String,
}

impl KnowledgeBase {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    /// Add a document, or save `replacing` (its id and the version that was
    /// edited) with new text and readers.
    pub async fn save(
        &self,
        company: CompanyId,
        replacing: Option<(DocumentId, u32)>,
        draft: DocumentDraft,
        author: &str,
    ) -> MemoryResult<SaveOutcome> {
        self.write(company, replacing, draft, author, false).await
    }

    /// Whether an import would take this document, and how many values in it
    /// would be stored as `[redacted]`. The same policy as for one the owner
    /// adds; who may read it is not looked at.
    pub fn judge_import(draft: DocumentDraft) -> Result<usize, SaveRefusal> {
        check(draft, "").map(|(_, hidden_values)| hidden_values)
    }

    /// Add a document from an exported company. Unlike [`save`](Self::save)
    /// it may have no readers left: it then stays closed until the owner
    /// chooses some, and is not lost.
    pub async fn import(
        &self,
        company: CompanyId,
        draft: DocumentDraft,
        author: &str,
    ) -> MemoryResult<SaveOutcome> {
        self.write(company, None, draft, author, true).await
    }

    async fn write(
        &self,
        company: CompanyId,
        replacing: Option<(DocumentId, u32)>,
        draft: DocumentDraft,
        author: &str,
        may_be_closed: bool,
    ) -> MemoryResult<SaveOutcome> {
        let (checked, hidden_values) = match check(draft, author) {
            Ok(ok) => ok,
            Err(refusal) => return Ok(SaveOutcome::Refused { refusal }),
        };
        let nobody = match &checked.audience {
            Audience::Company => false,
            Audience::Department { department } => department.is_none(),
            Audience::Employees { employees } => employees.is_empty(),
        };
        if nobody && !may_be_closed {
            return Ok(SaveOutcome::Refused {
                refusal: SaveRefusal::NoReaders,
            });
        }
        let written = store::write(&self.pool, company, replacing, &checked).await?;
        Ok(match written {
            Ok(document) => SaveOutcome::Saved {
                document,
                hidden_values,
            },
            Err(refusal) => SaveOutcome::Refused { refusal },
        })
    }

    /// Delete a document with its passages, index entries and readers.
    /// `false` when the company has no such document.
    pub async fn delete(&self, company: CompanyId, id: DocumentId) -> MemoryResult<bool> {
        Ok(store::delete(&self.pool, company, id).await?)
    }

    /// The company's documents for a person, last changed first.
    pub async fn list(&self, company: CompanyId, shown: Shown) -> MemoryResult<Vec<DocumentInfo>> {
        Ok(store::list(&self.pool, company, shown).await?)
    }

    /// A document with its text, for a person.
    pub async fn get(
        &self,
        company: CompanyId,
        id: DocumentId,
        shown: Shown,
    ) -> MemoryResult<Option<Document>> {
        Ok(store::get(&self.pool, company, id, shown).await?)
    }

    /// Search for a person: the best passage of each document.
    pub async fn search(
        &self,
        company: CompanyId,
        query: &str,
        shown: Shown,
        limit: usize,
    ) -> MemoryResult<Vec<PassageHit>> {
        let Some(expression) = text::fts_prefix_expression(query) else {
            return Ok(Vec::new());
        };
        let found = store::search(&self.pool, company, &expression, shown).await?;
        Ok(at_most_per_document(found, 1, limit))
    }

    /// Search for an employee, in the documents they may read now.
    pub async fn search_as(
        &self,
        reader: Reader,
        query: &str,
        limit: usize,
    ) -> MemoryResult<Vec<PassageHit>> {
        let Some(expression) = text::fts_prefix_expression(query) else {
            return Ok(Vec::new());
        };
        let found = store::search_as(&self.pool, reader, &expression).await?;
        Ok(at_most_per_document(found, MAX_HITS_PER_DOCUMENT, limit))
    }

    /// Passages worth handing over with a piece of work, unasked: only those
    /// that share at least two longer words with `about` (one, when it has
    /// only one).
    pub async fn suggest_as(
        &self,
        reader: Reader,
        about: &str,
        limit: usize,
    ) -> MemoryResult<Vec<PassageHit>> {
        let words: Vec<String> = text::search_terms(about)
            .into_iter()
            .filter(|t| t.chars().count() >= 4)
            .collect();
        let needed = words.len().min(2);
        let mut hits = self.search_as(reader, &words.join(" "), limit * 4).await?;
        hits.retain(|h| {
            let there = text::tokens(&format!("{} {}", h.title, h.text));
            let shared = words.iter().filter(|w| {
                let stem = text::word_stem(w);
                there.iter().any(|t| t.starts_with(stem))
            });
            shared.count() >= needed
        });
        hits.truncate(limit);
        Ok(hits)
    }

    /// Read a document as an employee, from part `from` (1 is the start) up
    /// to [`MAX_READ_CHARS`]. `None` when there is no such document, it is
    /// not for them (any more), or it has no such part.
    pub async fn read_as(
        &self,
        reader: Reader,
        id: DocumentId,
        from: u32,
    ) -> MemoryResult<Option<DocumentParts>> {
        Ok(store::read_as(&self.pool, reader, id, from.max(1)).await?)
    }
}

/// The policy for the text: sizes and no credentials.
fn check(draft: DocumentDraft, author: &str) -> Result<(Checked, usize), SaveRefusal> {
    let title = one_line(&draft.title);
    let file_name = draft
        .file_name
        .map(|n| one_line(&n))
        .filter(|n| !n.is_empty());
    let body: String = draft
        .body
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let body = body.trim_start_matches('\n').trim_end();
    if title.is_empty() {
        return Err(SaveRefusal::NoTitle);
    }
    let longest = [Some(&title), file_name.as_ref()]
        .into_iter()
        .flatten()
        .map(|l| l.chars().count())
        .max();
    if longest > Some(MAX_TITLE_CHARS) {
        return Err(SaveRefusal::TitleTooLong {
            limit_chars: MAX_TITLE_CHARS,
        });
    }
    if text::tokens(body).is_empty() {
        return Err(SaveRefusal::NoText);
    }
    let chars = body.chars().count();
    if chars > MAX_BODY_CHARS {
        return Err(SaveRefusal::TooLong {
            chars,
            limit_chars: MAX_BODY_CHARS,
        });
    }
    if let Some(what) = find_secret_in_label(&title)
        .or_else(|| file_name.as_deref().and_then(find_secret_in_label))
        .or_else(|| find_secret(body))
    {
        return Err(SaveRefusal::HoldsSecret { what: what.into() });
    }
    let (body, hidden_values) = redact_probable_counted(body);
    let checked = Checked {
        title,
        body,
        file_name,
        audience: draft.audience,
        author: author.to_string(),
    };
    Ok((checked, hidden_values))
}

fn one_line(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `limit` of `found` (best first), at most `each` per document.
fn at_most_per_document(found: Vec<PassageHit>, each: usize, limit: usize) -> Vec<PassageHit> {
    let mut kept: Vec<PassageHit> = Vec::new();
    for hit in found {
        if kept.len() >= limit {
            break;
        }
        if kept.iter().filter(|k| k.document == hit.document).count() < each {
            kept.push(hit);
        }
    }
    kept
}
