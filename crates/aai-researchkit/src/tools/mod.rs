//! The `research.*` notebook tools. All are Low risk, need
//! [`crate::perm::RESEARCH_NOTEBOOK`], and mark their output untrusted, so
//! the registry fences it: notebook text comes from web pages.

mod read;
mod write;

use crate::store::{NotebookScope, NotebookStore};
use aai_core::RiskLevel;
use aai_tools::{
    Effect, ExecEnvironment, ResourceLimits, Tool, ToolContext, ToolDescriptor, ToolError,
    UNTRUSTED_TAG, defuse_tags,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub use read::{ResearchCheck, ResearchExport, ResearchList};
pub use write::{AddClaim, AddQuestion, AddQuote, AddSource};

/// Tag names stored text must never be able to open or close.
const FENCED_NAMES: &[&str] = &[UNTRUSTED_TAG, "quote"];

/// Stored (untrusted) text made safe to place inside the output.
pub(crate) fn safe(text: &str) -> String {
    defuse_tags(text, FENCED_NAMES)
}

/// One line of stored text, defused and shortened to `max` characters.
pub(crate) fn safe_line(text: &str, max: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = one.chars().take(max).collect();
    if one.chars().count() > max {
        cut.push('…');
    }
    safe(&cut)
}

pub(crate) fn describe(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
    effect: Effect,
    max_input_bytes: usize,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        output_description: output_description.to_string(),
        permission: crate::perm::RESEARCH_NOTEBOOK.to_string(),
        environment: ExecEnvironment::Workspace,
        timeout: Duration::from_secs(30),
        limits: ResourceLimits {
            max_output_bytes: 96 * 1024,
            max_input_bytes,
        },
        risk: RiskLevel::Low,
        effect,
        version: "1.0.0".to_string(),
    }
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub(crate) fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    opt_str(args, key).ok_or_else(|| ToolError::InvalidArguments(format!("{key} is required")))
}

pub(crate) fn opt_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Shared state of the tools: the store.
pub(crate) struct Kit {
    pub(crate) store: NotebookStore,
}

impl Kit {
    pub(crate) fn scope(ctx: &ToolContext) -> NotebookScope {
        NotebookScope::from_ctx(ctx)
    }
}

/// Every notebook tool over `store`.
pub fn all_tools(store: NotebookStore) -> Vec<Arc<dyn Tool>> {
    let kit = Arc::new(Kit { store });
    vec![
        Arc::new(AddQuestion::new(kit.clone())),
        Arc::new(AddSource::new(kit.clone())),
        Arc::new(AddQuote::new(kit.clone())),
        Arc::new(AddClaim::new(kit.clone())),
        Arc::new(ResearchList::new(kit.clone())),
        Arc::new(ResearchCheck::new(kit.clone())),
        Arc::new(ResearchExport::new(kit)),
    ]
}
