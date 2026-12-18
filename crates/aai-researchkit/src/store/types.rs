//! The notebook a call works on, and the inputs of a source write.

use crate::model::{SourceStatus, SourceType};
use aai_tools::ToolContext;
use chrono::{DateTime, Utc};

/// Which notebook a call works on: the task's, or the run's when there is no task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookScope {
    pub id: String,
    pub company_id: Option<String>,
    pub task_id: Option<String>,
    pub run_id: String,
    pub employee_id: String,
}

impl NotebookScope {
    /// Derived only from the runtime-built context, never from model arguments.
    pub fn from_ctx(ctx: &ToolContext) -> Self {
        let id = match &ctx.task_id {
            Some(t) => format!("task:{t}"),
            None => format!("run:{}", ctx.run_id),
        };
        Self {
            id,
            company_id: ctx.company_id.map(|c| c.to_string()),
            task_id: ctx.task_id.map(|t| t.to_string()),
            run_id: ctx.run_id.to_string(),
            employee_id: ctx.employee_id.to_string(),
        }
    }
}

/// A source to record.
#[derive(Debug, Clone)]
pub struct NewSource {
    pub url: String,
    pub title: String,
    pub publisher: Option<String>,
    pub source_type: SourceType,
    pub reliability_note: Option<String>,
    pub published_at: Option<String>,
    pub accessed_at: DateTime<Utc>,
    pub content_hash: Option<String>,
    pub status: SourceStatus,
}

/// What recording a source did.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceOutcome {
    Added,
    /// The URL (after normalisation) was already recorded; it was refreshed.
    Refreshed,
}
