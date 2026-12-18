//! Where a memory came from.

use super::*;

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
