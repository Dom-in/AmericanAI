//! Helpers shared by the local-runtime profiles (ollama, lm_studio,
//! llama_cpp, jan, vllm, localai, gpt4all). Not part of the profile CONTRACT;
//! each rule cites the runtime page that justifies it.

use crate::error::{ProviderError, truncate};
use crate::types::{InfoSource, Pricing};

/// Runs on the user's hardware: no per-token charge. Only used where the
/// runtime page says the model is local ("Pricing and free tier" sections).
pub(crate) fn local_pricing() -> Pricing {
    Pricing {
        input_per_mtok: 0.0,
        output_per_mtok: 0.0,
        source: InfoSource::Local,
    }
}

fn short(body: &str) -> String {
    truncate(body, 400)
}

/// GW-16, HEURISTIC. No runtime documents a distinct out-of-memory status;
/// the pages recommend `ModelIncompatible` "when the body mentions memory"
/// (ollama.md, lm-studio.md, llama-cpp.md, vllm.md, localai.md integration
/// tables). Jan's troubleshooting page quotes `failed to allocate ... buffer`,
/// `out of memory` and `cudaMalloc` (jan.md); LocalAI's scheduler says
/// `no node has enough free memory` (localai.md [S12]). A smaller model may
/// fit, retrying the same one will not, so this maps to a
/// `ModelIncompatible`-class error. Only 5xx bodies are considered.
pub(crate) fn out_of_memory(status: u16, body: &str) -> Option<ProviderError> {
    if !(500..=599).contains(&status) {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    let hit = ["memory", "failed to allocate", "cudamalloc"]
        .iter()
        .any(|n| lower.contains(n));
    hit.then(|| {
        ProviderError::Unsupported(format!(
            "model does not fit in memory (heuristic): {}",
            short(body)
        ))
    })
}

/// "Model not loaded" on a 4xx: llama-cpp.md (router with autoload off:
/// "`ModelIncompatible` if it is a 4xx") and lm-studio.md (JIT off: "If a 404
/// comes back, `ModelIncompatible`"). Auth and rate-limit statuses keep the
/// generic rules.
pub(crate) fn not_loaded(status: u16, body: &str) -> Option<ProviderError> {
    if !(400..=499).contains(&status) || matches!(status, 401 | 403 | 429) {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    (lower.contains("not loaded") || lower.contains("unloaded"))
        .then(|| ProviderError::ModelNotFound(format!("model not loaded: {}", short(body))))
}

/// GW-17. llama.cpp's context error is quoted by Jan's troubleshooting page
/// (which bundles llama.cpp): `request (N tokens) exceeds the available
/// context size (M)` (llama-cpp.md "Context exceeded", jan.md). The generic
/// needles in `error.rs` do not match "context size".
pub(crate) fn context_size(status: u16, body: &str) -> Option<ProviderError> {
    if !(400..=499).contains(&status) {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    (lower.contains("exceeds the available context size") || lower.contains("context size"))
        .then(|| ProviderError::ContextTooLong(short(body)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn heuristics_only_fire_on_their_status_ranges() {
        assert!(out_of_memory(400, "out of memory").is_none());
        assert_eq!(
            out_of_memory(500, "CUDA out of memory").map(|e| e.class()),
            Some(FailureClass::ModelIncompatible)
        );
        assert!(not_loaded(401, "model not loaded").is_none());
        assert!(context_size(500, "context size").is_none());
    }
}
