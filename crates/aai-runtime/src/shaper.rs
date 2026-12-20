//! Request shaping: the hook through which the application keeps requests
//! small (tool subsets, truncated tool outputs, repeat-read notes, history
//! compaction, prompt-cache marks).
//!
//! The runtime stays provider- and policy-neutral: it calls a
//! [`RequestShaper`] while it rebuilds each request, and the application
//! implements it (on top of `aai-context`). Shaping changes only what is
//! *sent*: the run's transcript in the store is never rewritten, so nothing
//! of the conversation or of tool state is lost, and a later model (or a
//! different policy) can always rebuild from the full record.

use crate::state::Run;
use aai_gateway::{ChatRequest, Message, ToolSpec};

/// How the runtime asks the application to shape a run's requests. Every
/// method has a "do nothing" default.
pub trait RequestShaper: Send + Sync {
    /// The transcript as the model should see it, derived from the stored
    /// one. Implementations must keep the first message, keep every tool
    /// call together with its results, and fence any text taken from tool
    /// output as untrusted data.
    fn transcript(&self, _run: &Run, transcript: &[Message]) -> Vec<Message> {
        transcript.to_vec()
    }

    /// The final request: tool subset, order and cache marks. `transcript`
    /// is the full stored transcript (for recent tool use). Must not add a
    /// tool the run's executor did not offer, apart from
    /// [`RequestShaper::runtime_tools`].
    fn request(&self, _run: &Run, _transcript: &[Message], req: ChatRequest) -> ChatRequest {
        req
    }

    /// What sending the older part of the transcript as a summary from now
    /// on would do, or `None` when it would free too little to be worth it.
    /// Must not call a model. Once the owner takes the offer, the run
    /// carries it as [`crate::CompactionMark`] and
    /// [`RequestShaper::transcript`] must honour it.
    fn compaction_offer(&self, _run: &Run, _transcript: &[Message]) -> Option<CompactionOffer> {
        None
    }

    /// Read-only helper tools the shaper answers itself (for example "load
    /// more tools" and "fetch the rest of a truncated output").
    fn runtime_tools(&self, _run: &Run) -> Vec<ToolSpec> {
        vec![]
    }

    /// The answer to a call of one of [`RequestShaper::runtime_tools`], or
    /// `None` when `tool` is not one of them. Answers may only expose what
    /// the run already has (its own stored outputs, its allowed tools).
    fn answer(
        &self,
        _run: &Run,
        _transcript: &[Message],
        _tool: &str,
        _arguments: &serde_json::Value,
    ) -> Option<String> {
        None
    }
}

/// What condensing a run's older messages would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionOffer {
    /// Transcript messages before this index would be sent as a summary.
    pub messages: u32,
    /// Estimated tokens the next request would be smaller by.
    pub frees_tokens: u32,
}

/// No shaping: requests are sent as rebuilt.
pub struct NoShaping;

impl RequestShaper for NoShaping {}
