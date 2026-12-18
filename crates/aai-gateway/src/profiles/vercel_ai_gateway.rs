//! Vercel AI Gateway profile (tracker GW-1).
//!
//! Source for every fact here: `docs/integrations/providers/vercel-ai-gateway.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// "Values are strings in USD per token (sample: `"input": "0.000002"`)"
/// (doc: "Model discovery"). The generic parser reads `pricing.input` as
/// per million, which would store prices a million times too low.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// "The generic `from_http` already produces this mapping" (doc:
/// "Integration notes"): 401 Auth, 402 QuotaExhausted (including
/// `quota_for_entity_exceeded`), 403 Auth, 404 ModelNotFound, 429
/// RateLimited, 5xx Server.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// `GET /v1/models` (doc: "Model discovery"): `context_window`, `max_tokens`
/// (max output), `type`, `tags`, `modalities.input`, and `pricing.input` /
/// `output` as per-token strings. Only `language` and `embedding` types are
/// kept ("skip non-`language` `type`s for chat"; embeddings have their own
/// endpoint).
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let kind = m["type"].as_str();
    if !matches!(kind, None | Some("language") | Some("embedding")) {
        return None;
    }
    let mut info = ModelInfo::basic(m["id"].as_str()?);
    if let Some(n) = m["name"].as_str() {
        info.display_name = n.to_string();
    }
    info.context_window = m["context_window"].as_u64().map(|n| n as u32);
    info.max_output_tokens = m["max_tokens"].as_u64().map(|n| n as u32);

    let price = |k: &str| {
        let v = &m["pricing"][k];
        PRICE.usd_per_million(v.as_f64().or_else(|| v.as_str()?.parse().ok())?)
    };
    if let (Some(i), Some(o)) = (price("input"), price("output")) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    }

    let caps = &mut info.capabilities;
    if kind == Some("embedding") {
        caps.embeddings = Support::Yes;
    } else {
        caps.streaming = Support::Yes; // doc: "Capabilities"
    }
    if let Some(tags) = m["tags"].as_array() {
        let has = |s: &str| tags.iter().any(|t| t.as_str() == Some(s));
        caps.tools = Support::from_bool(has("tool-use"));
        caps.reasoning = Support::from_bool(has("reasoning"));
        caps.vision = Support::from_bool(has("vision"));
    }
    if let Some(mods) = m["modalities"]["input"].as_array() {
        let has = |s: &str| mods.iter().any(|x| x.as_str() == Some(s));
        if has("image") {
            caps.vision = Support::Yes;
        }
        caps.audio_input = Support::from_bool(has("audio"));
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

    /// Field names and the price sample (`"input": "0.000002"`) from the doc.
    fn sample() -> Value {
        json!({"object": "list", "data": [
            {"id": "anthropic/claude-opus-5", "object": "model", "created": 1755815280,
             "released": 1764547200, "owned_by": "anthropic", "name": "Claude Opus 5",
             "context_window": 200000, "max_tokens": 64000, "type": "language",
             "tags": ["tool-use", "reasoning", "vision", "file-input"],
             "modalities": {"input": ["text", "image", "pdf"], "output": ["text"]},
             "pricing": {"input": "0.000002", "output": "0.00001",
                         "input_cache_read": "0.0000002"}},
            {"id": "openai/text-embedding-3-small", "object": "model", "type": "embedding",
             "pricing": {"input": "0.00000002", "output": "0"}},
            {"id": "openai/gpt-image-1", "object": "model", "type": "image"}
        ]})
    }

    #[test]
    fn prices_are_per_token() {
        let models = parse_models(&sample()).unwrap().unwrap();
        let p = models[0].pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 2.0).abs() < 1e-9);
        assert!((p.output_per_mtok - 10.0).abs() < 1e-9);
    }

    #[test]
    fn reads_limits_and_tags() {
        let models = parse_models(&sample()).unwrap().unwrap();
        let m = &models[0];
        assert_eq!(m.display_name, "Claude Opus 5");
        assert_eq!(m.context_window, Some(200000));
        assert_eq!(m.max_output_tokens, Some(64000));
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.reasoning, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::Yes);
        assert_eq!(m.capabilities.audio_input, Support::No);
    }

    #[test]
    fn skips_non_chat_types() {
        let models = parse_models(&sample()).unwrap().unwrap();
        let ids: Vec<_> = models.iter().map(|m| m.model_id.as_str()).collect();
        assert_eq!(
            ids,
            ["anthropic/claude-opus-5", "openai/text-embedding-3-small"]
        );
        assert_eq!(models[1].capabilities.embeddings, Support::Yes);
    }

    #[test]
    fn rate_limit_body_uses_generic_rule() {
        let body = r#"{"error":{"message":"Rate limit exceeded","type":"rate_limit_exceeded"}}"#;
        assert_eq!(classify(429, body, None), None);
        assert!(matches!(
            ProviderError::from_http(429, body, None),
            ProviderError::RateLimited { .. }
        ));
    }
}
