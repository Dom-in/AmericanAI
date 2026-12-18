//! DeepInfra profile. Facts from `docs/integrations/providers/deepinfra.md`
//! (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// deepinfra.md "Rate limits and usage info" → error codes: 429 (rate limit,
/// "Model busy", `engine_overloaded`), 402 (needs funding), 401/403, 422,
/// 404 `model_deprecated`. All match the generic rules (404 → ModelNotFound).
/// Outage codes are unconfirmed, so 5xx stays generic too.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// deepinfra.md "Model discovery": `GET /v1/models` returns
/// `{object:"list", data:[{id, owned_by, metadata?}]}` where `metadata` holds
/// `context_length`, `max_tokens`, `pricing` and `tags`. `tags` always includes
/// the surface (e.g. `chat`) and may include `vision` and `reasoning`.
/// Models whose tags name another surface are skipped, so embedding or image
/// models are not offered as chat models. Returns `None` when no item carries
/// `metadata` (the generic parser fits).
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    if !items.iter().any(|m| m["metadata"].is_object()) {
        return None;
    }
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let id = m["id"].as_str()?;
    let meta = &m["metadata"];
    let tags: Vec<&str> = meta["tags"]
        .as_array()
        .map(|t| t.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !tags.is_empty() && !tags.contains(&"chat") {
        return None;
    }
    let mut info = ModelInfo::basic(id);
    info.context_window = meta["context_length"].as_u64().map(|n| n as u32);
    // Listed next to `context_length`, so read as the output cap (the docs'
    // integration notes map it the same way).
    info.max_output_tokens = meta["max_tokens"].as_u64().map(|n| n as u32);
    info.capabilities.streaming = Support::Yes;
    if !tags.is_empty() {
        info.capabilities.vision = Support::from_bool(tags.contains(&"vision"));
        info.capabilities.reasoning = Support::from_bool(tags.contains(&"reasoning"));
    }
    // `metadata.pricing.input_tokens`/`output_tokens`: units unconfirmed (the
    // native list uses cents), so no price is stored; see PRICE.
    info.details = m.clone();
    Some(info)
}

/// deepinfra.md "Model discovery": units of the OpenAI list's pricing are
/// unconfirmed.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// deepinfra.md "OpenAI compatibility": no list of unsupported parameters is
/// given, so nothing is removed.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Value {
        json!({
            "object": "list",
            "data": [
                {"id": "deepseek-ai/DeepSeek-V3.2", "owned_by": "deepinfra",
                 "metadata": {"context_length": 163840, "max_tokens": 16384,
                    "pricing": {"input_tokens": 0.27, "output_tokens": 0.4, "cache_read_tokens": 0.2},
                    "tags": ["chat", "reasoning", "prompt_cache"]}},
                {"id": "Qwen/Qwen3-VL", "owned_by": "deepinfra",
                 "metadata": {"context_length": 32768, "tags": ["chat", "vision"]}},
                {"id": "BAAI/bge-m3", "owned_by": "deepinfra",
                 "metadata": {"tags": ["embeddings"]}},
                {"id": "plain", "owned_by": "deepinfra"}
            ]
        })
    }

    #[test]
    fn reads_metadata_and_filters_to_chat() {
        let models = parse_models(&list()).unwrap().unwrap();
        let ids: Vec<_> = models.iter().map(|m| m.model_id.as_str()).collect();
        assert_eq!(ids, ["deepseek-ai/DeepSeek-V3.2", "Qwen/Qwen3-VL", "plain"]);
        let m = &models[0];
        assert_eq!(m.context_window, Some(163840));
        assert_eq!(m.max_output_tokens, Some(16384));
        assert_eq!(m.capabilities.reasoning, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
        assert!(m.pricing.is_none(), "units unconfirmed");
        assert_eq!(models[1].capabilities.vision, Support::Yes);
        assert_eq!(models[2].capabilities.vision, Support::Unknown);
    }

    #[test]
    fn list_without_metadata_is_generic() {
        let v = json!({"object": "list", "data": [{"id": "a", "owned_by": "x"}]});
        assert!(parse_models(&v).is_none());
        assert!(classify(402, "", None).is_none());
        assert_eq!(PRICE.usd_per_million(1.0), None);
    }
}
