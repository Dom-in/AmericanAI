//! What was handed to an employee for a piece of work, as recorded when it
//! was: the sources of an answer that can be vouched for.

use super::{DocumentId, DocumentParts, KnowledgeBase, PassageHit, Shown, store};
use crate::error::MemoryResult;
use aai_core::id::{CompanyId, RunId};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// The piece of work passages were handed over for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Work {
    Run(RunId),
    /// A chat answer written by an agent program, which has no run.
    Reply(String),
}

impl Work {
    pub(super) fn key(&self) -> String {
        match self {
            Self::Run(id) => format!("run:{id}"),
            Self::Reply(id) => format!("reply:{id}"),
        }
    }
}

/// Consecutive parts of one version of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedOver {
    pub document: DocumentId,
    pub title: String,
    pub version: u32,
    pub first: u32,
    pub last: u32,
}

impl From<&PassageHit> for HandedOver {
    fn from(h: &PassageHit) -> Self {
        Self {
            document: h.document,
            title: h.title.clone(),
            version: h.version,
            first: h.part,
            last: h.part,
        }
    }
}

impl HandedOver {
    pub fn read(document: DocumentId, r: &DocumentParts) -> Self {
        Self {
            document,
            title: r.title.clone(),
            version: r.version,
            first: r.first,
            last: r.last,
        }
    }
}

/// How the document stands now against what was handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    Unchanged,
    Changed,
    Deleted,
}

/// A document an employee was given parts of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    pub document: DocumentId,
    pub title: String,
    pub version: u32,
    /// First and last part of each piece.
    pub parts: Vec<(u32, u32)>,
    pub state: SourceState,
    /// When the document was last saved; `None` once it is deleted.
    pub saved_at: Option<DateTime<Utc>>,
    /// Another document has the same name, so the name alone does not say which.
    pub same_name: bool,
}

/// The sources of one piece of work, as far as the person may see them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Sources {
    /// In the order they were handed over.
    pub documents: Vec<Source>,
    /// Documents that were handed over too, but are not for this person.
    pub hidden: usize,
}

impl KnowledgeBase {
    /// Remember what is being handed over for `work`.
    pub async fn record_handed_over(
        &self,
        company: CompanyId,
        work: &Work,
        pieces: &[HandedOver],
    ) -> MemoryResult<()> {
        Ok(store::record_handed_over(&self.pool, company, &work.key(), pieces).await?)
    }

    /// The sources of each of `works`; work that got nothing is left out.
    /// A person who sees only the documents for the whole company is told
    /// how many others there were, not which.
    pub async fn sources(
        &self,
        company: CompanyId,
        works: &[Work],
        shown: Shown,
    ) -> MemoryResult<HashMap<Work, Sources>> {
        let mut out = HashMap::new();
        for work in works {
            let found = store::sources(&self.pool, company, &work.key(), shown).await?;
            if !found.documents.is_empty() || found.hidden > 0 {
                out.insert(work.clone(), found);
            }
        }
        Ok(out)
    }
}
