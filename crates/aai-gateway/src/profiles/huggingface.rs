//! Hugging Face Inference Providers profile (tracker GW-2).
//!
//! Source for every fact here: `docs/integrations/providers/huggingface.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// Per-provider `pricing.input` / `output` are "USD per million tokens
/// (numbers)" (doc: "Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

/// The router's own error codes (402, 429, 401/403) are only reported in
/// forum threads and are **unconfirmed** (doc: "Rate limits and usage
/// info"); the doc's recommended mapping is what `from_http` already does.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// `GET /v1/models` nests context length, prices and tool flags per serving
/// provider under `providers[]` (doc: "Model discovery"). Aggregation follows
/// the doc's suggestion ("Integration notes"): over providers whose `status`
/// is not `error`, take the largest `context_length` and
/// `max_completion_tokens`, the lowest `pricing.input` and `pricing.output`,
/// and a capability is `Yes` if any provider reports it. The router picks the
/// provider per request, so the price is an estimate unless the model id is
/// pinned with a `:provider` suffix.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let mut info = ModelInfo::basic(m["id"].as_str()?);
    let empty = Vec::new();
    let live: Vec<&Value> = m["providers"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|p| p["status"].as_str() != Some("error"))
        .collect();

    let max_of = |k: &str| live.iter().filter_map(|p| p[k].as_u64()).max();
    info.context_window = max_of("context_length").map(|n| n as u32);
    info.max_output_tokens = max_of("max_completion_tokens").map(|n| n as u32);

    let min_price = |k: &str| {
        live.iter()
            .filter_map(|p| PRICE.usd_per_million(p["pricing"][k].as_f64()?))
            .min_by(f64::total_cmp)
    };
    if let (Some(i), Some(o)) = (min_price("input"), min_price("output")) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    }

    let any = |k: &str| {
        let flags: Vec<bool> = live.iter().filter_map(|p| p[k].as_bool()).collect();
        if flags.is_empty() {
            Support::Unknown
        } else {
            Support::from_bool(flags.contains(&true))
        }
    };
    let caps = &mut info.capabilities;
    caps.streaming = Support::Yes; // OpenAI-compatible chat (doc: "Capabilities")
    caps.tools = any("supports_tools");
    caps.structured_output = any("supports_structured_output");
    if let Some(mods) = m["architecture"]["input_modalities"].as_array() {
        let has = |s: &str| mods.iter().any(|x| x.as_str() == Some(s));
        caps.vision = Support::from_bool(has("image"));
        caps.audio_input = Support::from_bool(has("audio"));
    }
    // "The `reasoning` object maps directly to `capabilities.reasoning`."
    if m["reasoning"].is_object() {
        caps.reasoning = Support::Yes;
    }
    info.details = m.clone();
    Some(info)
}

/// Nothing documented as rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Field names from the doc's "Model discovery" list; values illustrative.
    fn sample() -> Value {
        json!({"object": "list", "data": [{
            "id": "deepseek-ai/DeepSeek-R1",
            "object": "model",
            "created": 1737331200,
            "owned_by": "deepseek-ai",
            "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
            "reasoning": {"mandatory": true, "default_enabled": true},
            "providers": [
                {"provider": "novita", "status": "live", "context_length": 64000,
                 "max_completion_tokens": 16000,
                 "pricing": {"input": 0.7, "output": 2.5},
                 "supports_tools": false, "supports_structured_output": false},
                {"provider": "together", "status": "live", "context_length": 163840,
                 "pricing": {"input": 3.0, "output": 7.0},
                 "supports_tools": true, "supports_structured_output": true},
                {"provider": "broken", "status": "error", "context_length": 999999,
                 "pricing": {"input": 0.0, "output": 0.0}, "is_free": true}
            ]
        }, {
            "id": "Qwen/Qwen2.5-VL-7B-Instruct",
            "object": "model",
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
            "providers": []
        }]})
    }

    #[test]
    fn aggregates_live_providers() {
        let models = parse_models(&sample()).unwrap().unwrap();
        let r1 = &models[0];
        assert_eq!(r1.context_window, Some(163840));
        assert_eq!(r1.max_output_tokens, Some(16000));
        let p = r1.pricing.as_ref().unwrap();
        assert_eq!((p.input_per_mtok, p.output_per_mtok), (0.7, 2.5));
        assert_eq!(r1.capabilities.tools, Support::Yes);
        assert_eq!(r1.capabilities.structured_output, Support::Yes);
        assert_eq!(r1.capabilities.reasoning, Support::Yes);
        assert_eq!(r1.capabilities.vision, Support::No);
    }

    #[test]
    fn model_without_providers_keeps_unknowns() {
        let models = parse_models(&sample()).unwrap().unwrap();
        let vl = &models[1];
        assert_eq!(vl.context_window, None);
        assert_eq!(vl.pricing, None);
        assert_eq!(vl.capabilities.tools, Support::Unknown);
        assert_eq!(vl.capabilities.vision, Support::Yes);
    }

    #[test]
    fn non_list_body_falls_back() {
        assert!(parse_models(&json!({"error": "x"})).is_none());
        assert_eq!(classify(402, "{}", None), None);
    }
}
