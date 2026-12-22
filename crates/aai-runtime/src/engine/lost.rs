//! What the owner reads when the run's only usable model failed and nothing
//! can take over: that model, what went wrong with it and what helps, instead
//! of only the router's "all options exhausted".
//!
//! The sentences are fixed English: the desktop app recognises them
//! (`apps/desktop/src/lib/backendText.ts`, `run.lost.*`) and shows them in the
//! owner's language. Change both together.

use crate::model::{FailureKind, ModelFailure, ModelRef};

/// The model cannot use tools, and work always sends them.
pub const LOST_NO_TOOLS: &str = "cannot use tools, which this work needs, and no other model can take it over. \
     Choose a model that can use tools, or add another model.";
/// The model kept writing tool calls its server could not read.
pub const LOST_BAD_TOOL_CALLS: &str = "wrote tool calls that could not be read, also when asked again, and no other model can take it over. \
     Small models often cannot use tools reliably: choose a larger model, or add another model.";
/// A passing fault: the model did not answer, also after the client's retries.
pub const LOST_NO_ANSWER: &str = "did not answer, also when tried again, and no other model can take it over. \
     The work is tried again later.";
/// Any other reason the model cannot serve this request.
pub const LOST_FAILED: &str = "could not do this work, and no other model can take it over. \
     Choose another model, or add one.";

/// `<model> on "<provider>" <what happened> Last error: <the provider's words>`,
/// or `None` when the router's own text says more: a usage limit, rejected
/// credentials or a removed account come with when and what to fix.
pub(super) fn lost_model_reason(model: &ModelRef, cause: &ModelFailure) -> Option<String> {
    let what = match (cause.code.as_str(), cause.kind) {
        ("no_tool_support", _) => LOST_NO_TOOLS,
        ("tool_call_unreadable", _) => LOST_BAD_TOOL_CALLS,
        (_, FailureKind::Transient) => LOST_NO_ANSWER,
        (_, FailureKind::ModelIncompatible) => LOST_FAILED,
        _ => return None,
    };
    Some(format!(
        "{} on \"{}\" {what} Last error: {}",
        model.model_id, model.provider, cause.message
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_core::id::AccountId;

    fn model() -> ModelRef {
        ModelRef {
            account_id: AccountId::new(),
            model_id: "qwen3.5:4b".into(),
            provider: "Ollama (Ollama)".into(),
            context_window: None,
        }
    }

    #[test]
    fn names_the_model_what_failed_and_the_providers_words() {
        let cause = ModelFailure::new(
            FailureKind::ModelIncompatible,
            "no_tool_support",
            "not supported by this provider: the model cannot use tools: ...",
        );
        let text = lost_model_reason(&model(), &cause).unwrap();
        assert!(
            text.starts_with(&format!(
                "qwen3.5:4b on \"Ollama (Ollama)\" {LOST_NO_TOOLS}"
            )),
            "{text}"
        );
        assert!(text.ends_with(
            "Last error: not supported by this provider: the model cannot use tools: ..."
        ));
        let timeout = ModelFailure::new(FailureKind::Transient, "timeout", "timed out");
        assert!(
            lost_model_reason(&model(), &timeout)
                .unwrap()
                .contains(LOST_NO_ANSWER)
        );
        let bad = ModelFailure::new(FailureKind::ModelIncompatible, "tool_call_unreadable", "x");
        assert!(
            lost_model_reason(&model(), &bad)
                .unwrap()
                .contains(LOST_BAD_TOOL_CALLS)
        );
        let big = ModelFailure::new(FailureKind::ModelIncompatible, "context_too_long", "x");
        assert!(
            lost_model_reason(&model(), &big)
                .unwrap()
                .contains(LOST_FAILED)
        );
        // The router's text tells when a limit ends: kept.
        let limit = ModelFailure::new(FailureKind::AccountUnavailable, "rate_limited", "x");
        assert_eq!(lost_model_reason(&model(), &limit), None);
    }
}
