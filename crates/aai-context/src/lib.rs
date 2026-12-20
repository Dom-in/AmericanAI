//! AmericanAI context economy: keeping token usage low for every employee on
//! every provider.
//!
//! Domain crate (depends only on `aai-gateway`, for the neutral request
//! types). Everything here is a pure function over those types: no provider
//! calls, no storage, no model calls. The runtime and gateway call it while
//! building a request; see `WIRING.md` in this crate.
//!
//! | Technique | Module |
//! |---|---|
//! | Token estimates, pluggable exact counts | [`tokens`] |
//! | Prompt-cache ordering and breakpoints | [`cache`] |
//! | Sending only the tools a task needs | [`tools`] |
//! | Head/tail and JSON-aware output truncation | [`truncate`] |
//! | Cargo and git output filters | [`cmdout`] |
//! | History compaction with intact tool pairs | [`compact`] |
//! | "Unchanged since turn N" for repeat reads | [`reads`] |
//! | `max_tokens` and thinking budgets per task kind | [`caps`] |
//! | What fills a request, by kind | [`meter`] |
//! | Settings, overrides and the savings report | [`policy`] |
//!
//! Token figures are estimates unless a provider's counter was plugged in;
//! the types say which.

pub mod cache;
pub mod caps;
pub mod cmdout;
pub mod compact;
mod fence;
pub mod meter;
pub mod policy;
pub mod reads;
pub mod tokens;
pub mod tools;
pub mod truncate;

#[cfg(test)]
mod testutil;

pub use cache::{Breakpoint, BreakpointAt, CacheCapability, CacheInput, CachePlan, plan_cache};
pub use caps::{CapSuggestion, OutputCap, TaskKind, default_caps, step_caps, suggest_caps};
pub use cmdout::{CommandKind, Filtered, detect_command, filter_command_output, shape_tool_output};
pub use compact::{
    Compacted, CompactionPlan, CompactionSettings, DigestSummariser, Entry, EntryKind, Summariser,
    SummaryError, apply_compaction, compact, compact_through, compaction_boundary, plan_compaction,
    plan_compaction_through,
};
pub use meter::{ContextMeasure, ContextPart, ContextShare, measure_context};
pub use policy::{ContextPolicy, PolicyOverride, Saving, SavingsReport, Technique};
pub use reads::{ReadOutcome, ReadTracker};
pub use tokens::{
    CountSource, ExactCounter, HeuristicCounter, PluggedCounter, TokenCount, TokenCounter,
};
pub use tools::{
    MORE_TOOL_NAME, ToolEntry, ToolNeeds, ToolSelection, resolve_more_request, select_tools,
};
pub use truncate::{
    FETCH_TOOL_NAME, FetchHandle, OutputLimit, OutputLimits, Truncated, fetch_slice,
    truncate_output,
};
