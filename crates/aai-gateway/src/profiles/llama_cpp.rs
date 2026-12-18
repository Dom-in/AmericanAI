//! llama.cpp (`llama-server`) profile. Facts: docs/integrations/providers/
//! llama-cpp.md. Router `/models` shape (`data[]`, `id`, `status.value`,
//! `status.failed`, `status.exit_code`) is from the cited README [S1].

use super::local_common::{context_size, local_pricing, not_loaded, out_of_memory};
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::{ModelInfo, Support};
use serde_json::{Value, json};
use std::time::Duration;

/// No prices; local only (llama-cpp.md "Pricing").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// llama-cpp.md integration table. The 503 "Loading model" answer is left to
/// the generic rules (Transient, "Keep").
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    context_size(status, body) // GW-17
        .or_else(|| not_loaded(status, body))
        .or_else(|| out_of_memory(status, body)) // GW-16 heuristic
}

/// Parse `GET /v1/models` (single model: `meta.n_ctx_train`,
/// `architecture.input_modalities`) or router `GET /models` (`status.value`).
/// A plain list without either returns `None` (generic parser).
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    let ours = items
        .iter()
        .any(|m| m["status"].is_object() || m.get("meta").is_some());
    if !ours {
        return None;
    }
    let mut out = Vec::new();
    for m in items {
        let Some(id) = m["id"].as_str() else {
            continue;
        };
        let mut info = ModelInfo::basic(id);
        info.pricing = Some(local_pricing());
        info.capabilities.streaming = Support::Yes;
        // `meta` can be null while loading.
        info.context_window = m["meta"]["n_ctx_train"].as_u64().map(|n| n as u32);
        info.size_bytes = m["meta"]["size"].as_u64();
        if let Some(mods) = m["architecture"]["input_modalities"].as_array() {
            info.capabilities.vision =
                Support::from_bool(mods.iter().any(|x| x.as_str() == Some("image")));
        }
        // Tools depend on `--jinja` and the chat template: left Unknown.
        let status = &m["status"];
        let state = status["value"].as_str();
        info.details = json!({
            // Direct server: the listed model is the served one.
            "loaded": state.is_none_or(|s| s == "loaded"),
            "status": state,
            "failed": status["failed"],
            "exit_code": status["exit_code"],
            // Quantization only appears in the id or path (llama-cpp.md).
        });
        out.push(info);
    }
    Some(Ok(out))
}

/// The adapter's `response_format` wrapper form is accepted and requests
/// always name a model (llama-cpp.md "Adapter", "Router mode"): no change.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn context_size_is_context_too_long() {
        let e = classify(
            400,
            "request (9000 tokens) exceeds the available context size (8192)",
            None,
        )
        .unwrap();
        assert!(matches!(e, ProviderError::ContextTooLong(_)));
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert!(classify(503, r#"{"error":{"type":"unavailable_error"}}"#, None).is_none());
    }

    #[test]
    fn reads_router_status_and_single_model_meta() {
        let router = json!({"data": [
            {"id": "gemma:Q4_K_M", "status": {"value": "loaded"}},
            {"id": "qwen", "status": {"value": "unloaded", "failed": true, "exit_code": 1}}
        ]});
        let ms = parse_models(&router).unwrap().unwrap();
        assert_eq!(ms[0].details["loaded"], true);
        assert_eq!(ms[1].details["loaded"], false);
        assert_eq!(ms[1].details["failed"], true);
        let single = json!({"object": "list", "data": [{"id": "m.gguf",
            "architecture": {"input_modalities": ["text", "image"]}, "meta": {"n_ctx_train": 131072}}]});
        let ms = parse_models(&single).unwrap().unwrap();
        assert_eq!(ms[0].context_window, Some(131072));
        assert_eq!(ms[0].capabilities.vision, Support::Yes);
        assert_eq!(ms[0].capabilities.tools, Support::Unknown);
        assert!(parse_models(&json!({"data": [{"id": "x"}]})).is_none());
    }
}
