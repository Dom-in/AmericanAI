//! Errors of the bundle crate.

use thiserror::Error;

pub type BundleResult<T> = Result<T, BundleError>;

#[derive(Debug, Error)]
pub enum BundleError {
    /// The bundle text is not acceptable: malformed, too large, unknown
    /// version, broken references. The message is safe to show the owner.
    #[error("the bundle was rejected: {0}")]
    Rejected(String),

    /// The integrity digest does not match the payload. This detects
    /// corruption or editing, not who made the bundle.
    #[error("the bundle's integrity check failed: {0}")]
    IntegrityMismatch(String),

    /// The import plan cannot be applied as it stands (missing inputs, a
    /// definition the target installation refuses).
    #[error("the import cannot be applied: {0}")]
    NotApplicable(String),

    /// The person applying the import may not do so.
    #[error("not allowed: {0}")]
    Forbidden(String),

    #[error("organisation: {0}")]
    Org(#[from] aai_org::OrgError),

    #[error("skills: {0}")]
    Skills(#[from] aai_skills::SkillError),

    #[error("automation: {0}")]
    Automation(#[from] aai_automation::AutomationError),

    #[error("MCP: {0}")]
    Mcp(#[from] aai_mcp::McpError),

    #[error("Knowledge Base: {0}")]
    Knowledge(#[from] aai_memory::MemoryError),

    /// Reading or recording which package an employee came from.
    #[error("employee origin: {0}")]
    Origin(#[from] aai_core::CoreError),

    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Applying failed part-way and undoing the partial import also failed
    /// for some items. Both the cause and every undo failure are listed.
    #[error("the import failed ({cause}) and could not be fully undone: {undo_failures:?}")]
    PartiallyApplied {
        cause: String,
        undo_failures: Vec<String>,
    },
}

impl BundleError {
    pub(crate) fn rejected(msg: impl Into<String>) -> Self {
        Self::Rejected(msg.into())
    }
}
