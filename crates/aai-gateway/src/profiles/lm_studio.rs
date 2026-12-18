//! LM Studio profile. Facts: docs/integrations/providers/lm-studio.md.
//! Identifier and name fields (`key`, `display_name`) are from the cited list
//! page [S10] <https://lmstudio.ai/docs/developer/rest/list>, checked 2026-12-18.

use super::local_common::{local_pricing, not_loaded, out_of_memory};
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::{ModelInfo, Support};
use serde_json::{Value, json};
use std::time::Duration;

/// No prices are listed; every model is local (lm-studio.md "Pricing").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// lm-studio.md integration table: model not loaded (JIT off) → a 404 is
/// `ModelIncompatible`; out of memory → heuristic (GW-16).
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    not_loaded(status, body).or_else(|| out_of_memory(status, body))
}

/// Parse native `GET /api/v1/models` (lm-studio.md "Model discovery").
/// An OpenAI `/v1/models` list (older versions) returns `None`: the generic
/// parser fits it.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let models = json["models"].as_array()?;
    let mut out = Vec::new();
    for m in models {
        let Some(key) = m["key"].as_str() else {
            continue;
        };
        let mut info = ModelInfo::basic(key);
        if let Some(n) = m["display_name"].as_str() {
            info.display_name = n.to_string();
        }
        info.context_window = m["max_context_length"].as_u64().map(|n| n as u32);
        info.size_bytes = m["size_bytes"].as_u64();
        info.pricing = Some(local_pricing());
        info.capabilities.streaming = Support::Yes;
        info.capabilities.embeddings = Support::from_bool(m["type"] == "embedding");
        // `capabilities` is absent for embedding and decision models.
        let caps = &m["capabilities"];
        if caps.is_object() {
            info.capabilities.vision = Support::from_bool(caps["vision"] == true);
            info.capabilities.tools = Support::from_bool(caps["trained_for_tool_use"] == true);
            info.capabilities.reasoning = Support::from_bool(!caps["reasoning"].is_null());
        }
        // Empty `loaded_instances` = installed but not loaded.
        let instances = m["loaded_instances"].as_array();
        let loaded_ctx: Vec<Value> = instances
            .into_iter()
            .flatten()
            .map(|i| i["config"]["context_length"].clone())
            .collect();
        info.details = json!({
            "loaded": instances.is_some_and(|a| !a.is_empty()),
            "loaded_context_lengths": loaded_ctx,
            "quantization": m["quantization"],
            "type": m["type"],
            "format": m["format"],
            "params": m["params_string"],
        });
        out.push(info);
    }
    Some(Ok(out))
}

/// No request field is documented as rejected (lm-studio.md "OpenAI
/// compatibility" lists only undocumented ones), so nothing is removed.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn reads_loaded_state_context_quantization_and_flags() {
        let v = json!({"models": [
            {"type": "llm", "key": "google/gemma", "display_name": "Gemma", "max_context_length": 131072,
             "size_bytes": 10, "quantization": {"name": "Q4_K_M", "bits_per_weight": 4},
             "capabilities": {"vision": true, "trained_for_tool_use": false},
             "loaded_instances": [{"id": "g", "config": {"context_length": 8192}}]},
            {"type": "embedding", "key": "nomic-embed", "loaded_instances": []}
        ]});
        let ms = parse_models(&v).unwrap().unwrap();
        assert_eq!(ms[0].display_name, "Gemma");
        assert_eq!(ms[0].context_window, Some(131072));
        assert_eq!(ms[0].capabilities.vision, Support::Yes);
        assert_eq!(ms[0].capabilities.tools, Support::No);
        assert_eq!(ms[0].details["loaded"], true);
        assert_eq!(ms[0].details["quantization"]["name"], "Q4_K_M");
        assert_eq!(ms[1].details["loaded"], false);
        assert_eq!(ms[1].capabilities.embeddings, Support::Yes);
        assert_eq!(ms[1].capabilities.vision, Support::Unknown);
        assert!(parse_models(&json!({"data": []})).is_none());
    }

    #[test]
    fn classifies_not_loaded() {
        let e = classify(404, "model not loaded", None).unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert!(classify(400, "bad field", None).is_none());
    }
}
