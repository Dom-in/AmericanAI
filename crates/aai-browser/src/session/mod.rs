//! Research sessions: the persisted record of what an employee searched for,
//! which pages it read, and the sources and excerpts behind its claims.

mod repo;

pub use repo::SessionRepo;

use crate::BrowserError;
use crate::audit::AuditOutcome;
use crate::document::WebDocument;
use crate::error::BudgetKind;
use crate::types::{Scope, SessionId, SourceId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Hard caps for one session. Enforced in code before and during each fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBudget {
    /// Fetch attempts, successful or not, including cache hits.
    pub max_pages: u32,
    /// Total decoded body bytes across all fetches.
    pub max_bytes: u64,
    /// Wall-clock lifetime of the session, measured from its creation.
    pub max_duration: Duration,
}

impl Default for SessionBudget {
    fn default() -> Self {
        Self {
            max_pages: 25,
            max_bytes: 20 * 1024 * 1024,
            max_duration: Duration::from_secs(15 * 60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchSession {
    pub id: SessionId,
    pub scope: Scope,
    /// Actor label that started the session; used for the audit trail of its fetches.
    pub created_by: String,
    pub question: String,
    pub budget: SessionBudget,
    pub pages_used: u32,
    pub bytes_used: u64,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

impl ResearchSession {
    pub fn bytes_remaining(&self) -> u64 {
        self.budget.max_bytes.saturating_sub(self.bytes_used)
    }

    /// Time left at `now`, or `None` when the session has run out.
    pub fn time_remaining(&self, now: DateTime<Utc>) -> Option<Duration> {
        let elapsed = (now - self.created_at).to_std().unwrap_or(Duration::ZERO);
        self.budget
            .max_duration
            .checked_sub(elapsed)
            .filter(|d| !d.is_zero())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionQuery {
    pub id: String,
    pub session_id: SessionId,
    pub query: String,
    pub provider: String,
    pub result_count: u32,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageVisit {
    pub id: String,
    pub session_id: SessionId,
    pub url: String,
    pub canonical_url: String,
    pub outcome: AuditOutcome,
    pub status: Option<u16>,
    pub bytes: u64,
    pub at: DateTime<Utc>,
}

/// A citable source. One per canonical URL per session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub session_id: SessionId,
    pub canonical_url: String,
    /// Final URL after redirects.
    pub url: String,
    /// Untrusted: the page's own title.
    pub title: Option<String>,
    pub accessed_at: DateTime<Utc>,
    /// SHA-256 of the body as last fetched in this session.
    pub content_hash: String,
}

/// A quotation backing a claim. Offsets are character (Unicode scalar value)
/// offsets into [`WebDocument::text`] of the document version `content_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Excerpt {
    pub id: String,
    pub source_id: SourceId,
    pub text: String,
    pub content_hash: String,
    pub start_char: usize,
    /// Exclusive.
    pub end_char: usize,
    pub created_at: DateTime<Utc>,
}

impl Excerpt {
    /// Whether this excerpt is exactly `doc.text[start_char..end_char]` of the same document version.
    pub fn verify(&self, doc: &WebDocument) -> bool {
        doc.provenance.content_hash == self.content_hash
            && slice_chars(&doc.text, self.start_char, self.end_char)
                .is_some_and(|s| s == self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    /// 1-based, stable for a session: sources are numbered in order of first access.
    pub number: u32,
    pub source: Source,
    pub excerpts: Vec<Excerpt>,
}

impl Citation {
    /// One reference entry. The title and quotes are untrusted page text.
    pub fn to_markdown(&self) -> String {
        let title = self
            .source
            .title
            .as_deref()
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty());
        let mut out = format!(
            "[{}] {} <{}> (accessed {}, sha256:{})",
            self.number,
            title.as_deref().unwrap_or("Untitled"),
            self.source.url,
            self.source.accessed_at.format("%Y-%m-%dT%H:%M:%SZ"),
            self.source
                .content_hash
                .get(..12)
                .unwrap_or(&self.source.content_hash),
        );
        for e in &self.excerpts {
            out.push_str(&format!(
                "\n    > \"{}\" (chars {}-{})",
                e.text.replace('\n', " "),
                e.start_char,
                e.end_char
            ));
        }
        out
    }
}

/// `text[start..end]` by character offsets, or `None` if the range is invalid.
pub fn slice_chars(text: &str, start: usize, end: usize) -> Option<&str> {
    if start >= end {
        return None;
    }
    let mut idx = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()));
    let s = idx.clone().nth(start)?;
    let e = idx.nth(end)?;
    text.get(s..e)
}

/// Map a refused page reservation to the precise error.
pub(crate) fn reservation_error(s: &ResearchSession) -> BrowserError {
    if s.closed_at.is_some() {
        BrowserError::SessionClosed(s.id.to_string())
    } else {
        BrowserError::BudgetExceeded {
            kind: BudgetKind::Pages,
            limit: u64::from(s.budget.max_pages),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_chars_uses_character_offsets() {
        let t = "héllo wörld";
        assert_eq!(slice_chars(t, 0, 5), Some("héllo"));
        assert_eq!(slice_chars(t, 6, 11), Some("wörld"));
        assert_eq!(slice_chars(t, 1, 2), Some("é"));
        assert_eq!(slice_chars(t, 6, 12), None, "past the end");
        assert_eq!(slice_chars(t, 3, 3), None, "empty range");
        assert_eq!(slice_chars(t, 5, 2), None);
    }
}
