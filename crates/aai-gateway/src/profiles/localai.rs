//! LocalAI profile. Facts: docs/integrations/providers/localai.md.
//! `/v1/models/capabilities` shape (`data[]` with `id`, `capabilities`,
//! `input_modalities`, `context_size`) is from the cited [S2]
//! <https://localai.io/docs/api/api-discovery/>, checked 2026-12-18.

use super::local_common::{local_pricing, out_of_memory};
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::{ModelInfo, Support};
use serde_json::{Value, json};
use std::time::Duration;

/// No per-token charge; LocalAI's own "cost tracking" is not a vendor bill
/// (localai.md "Pricing").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// localai.md integration table. `503 no node has enough free memory` and
/// backend OOM 500s → GW-16 heuristic. 503 cold-load/cooldown and 500
/// `could not load model` stay Transient here: "after a repeated load
/// failure" needs a counter, which belongs to the router, not a pure fn.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    out_of_memory(status, body)
}

/// Parse `GET /v1/models/capabilities` (GW-21). A plain `/v1/models` list
/// (no `capabilities` arrays) returns `None` for the generic parser.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    if !items.iter().any(|m| m["capabilities"].is_array()) {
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
        let caps: Vec<&str> = m["capabilities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let has = |s: &str| caps.contains(&s);
        let mods: Vec<&str> = m["input_modalities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        info.capabilities.tools = Support::from_bool(has("tools"));
        info.capabilities.vision = Support::from_bool(has("vision") || mods.contains(&"image"));
        info.capabilities.embeddings = Support::from_bool(has("embeddings"));
        info.capabilities.reasoning = Support::from_bool(has("thinking"));
        if !mods.is_empty() {
            info.capabilities.audio_input = Support::from_bool(mods.contains(&"audio"));
        }
        // `context_size`: model setting, else default setting, else 4096.
        info.context_window = m["context_size"].as_u64().map(|n| n as u32);
        info.details = json!({
            "capabilities": m["capabilities"],
            "description": m["description"],
            "output_modalities": m["output_modalities"],
        });
        out.push(info);
    }
    Some(Ok(out))
}

/// `json_object`, `json_schema` and `tool_choice: "auto"` are handled
/// (localai.md "OpenAI compatibility"): nothing to remove.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn reads_capabilities_and_context_size() {
        let v = json!({"object": "list", "data": [
            {"id": "qwen2.5-omni", "capabilities": ["chat", "vision", "tools"],
             "input_modalities": ["text", "image", "audio"], "context_size": 32768},
            {"id": "bert", "capabilities": ["embeddings"]}
        ]});
        let ms = parse_models(&v).unwrap().unwrap();
        assert_eq!(ms[0].capabilities.tools, Support::Yes);
        assert_eq!(ms[0].capabilities.vision, Support::Yes);
        assert_eq!(ms[0].capabilities.audio_input, Support::Yes);
        assert_eq!(ms[0].context_window, Some(32768));
        assert_eq!(ms[1].capabilities.embeddings, Support::Yes);
        assert_eq!(ms[1].capabilities.tools, Support::No);
        assert!(parse_models(&json!({"data": [{"id": "x"}]})).is_none());
    }

    #[test]
    fn scheduler_memory_error_is_model_incompatible() {
        let e = classify(503, "no node has enough free memory for model x", None).unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert!(classify(503, "model is loading", None).is_none());
    }
}
