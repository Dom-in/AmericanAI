//! xAI (Grok) profile. Facts from `docs/integrations/providers/xai.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the
//!   "Integration notes" mapping. What happens when prepaid credits run out
//!   or the spending limit is hit is **not documented**, so that is left to
//!   the generic keyword rules (which already catch "credit").
//! - Models: `GET /v1/language-models` carries prices, modalities and
//!   reasoning efforts but no context length ("Model discovery"); that shape
//!   is parsed here. `GET /v1/models` (OpenAI-style, with `context_length`)
//!   is left to the generic parser. The wrapper key of the language-models
//!   response is not documented, so both `models` and `data` are accepted.
//! - Requests: `max_tokens` is deprecated in favour of
//!   `max_completion_tokens` ("OpenAI compatibility").

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// "Model discovery": language-model prices are in USD cents per 100 million
/// tokens (USD per 1M = value / 10,000).
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::CentsPerHundredMillionTokens,
    currency: PriceCurrency::Usd,
};

pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    // "400: invalid argument, or an incorrect API key"; the notes say to
    // treat a 400 whose body mentions the API key as `Auth`.
    if status == 400 && body.to_ascii_lowercase().contains("api key") {
        return Some(ProviderError::Auth(truncate(body, 400)));
    }
    // 429 (`code: slow_down` ramp limit, team limit, capacity), 401/403,
    // 404, 422: the generic rules match.
    None
}

pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["models"].as_array().or(json["data"].as_array())?;
    // Only the language-models shape has prices; plain `/v1/models` is generic.
    if !items
        .iter()
        .any(|m| m.get("prompt_text_token_price").is_some())
    {
        return None;
    }
    let models = items
        .iter()
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            info.capabilities.streaming = Support::Yes;
            if let Some(mods) = m["input_modalities"].as_array() {
                info.capabilities.vision =
                    Support::from_bool(mods.iter().any(|x| x.as_str() == Some("image")));
            }
            if let Some(efforts) = m["capabilities"]["reasoning_effort"].as_array() {
                info.capabilities.reasoning = Support::from_bool(!efforts.is_empty());
            }
            let price = |k: &str| m[k].as_f64().and_then(|p| PRICE.usd_per_million(p));
            if let (Some(i), Some(o)) = (
                price("prompt_text_token_price"),
                price("completion_text_token_price"),
            ) {
                info.pricing = Some(Pricing {
                    input_per_mtok: i,
                    output_per_mtok: o,
                    source: InfoSource::Provider,
                });
            }
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

/// Move a deprecated `max_tokens` to `max_completion_tokens` unless the latter
/// is already set.
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    if let Some(v) = obj.remove("max_tokens") {
        obj.entry("max_completion_tokens").or_insert(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn bad_key_on_400_is_auth() {
        // The error body shape is unconfirmed in the doc; only the wording
        // "incorrect API key" (400) is documented.
        let e = classify(400, r#"{"error":"Incorrect API key provided"}"#, None).unwrap();
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
        assert_eq!(classify(400, r#"{"error":"invalid argument"}"#, None), None);
    }

    #[test]
    fn ramp_limit_uses_generic_rate_limit() {
        let body = r#"{"code":"slow_down","error":"Too Many Requests"}"#;
        assert_eq!(classify(429, body, None), None);
        assert_eq!(
            ProviderError::from_http(429, body, None).class(),
            FailureClass::Transient
        );
    }

    #[test]
    fn parses_language_models_prices_and_modalities() {
        // Field names from the doc's "Model discovery" section.
        let v = json!({"models": [{
            "id": "grok-4", "aliases": ["grok-4-latest"], "version": "1.0",
            "created": 1, "owned_by": "xai",
            "input_modalities": ["text", "image"], "output_modalities": ["text"],
            "prompt_text_token_price": 30000, "completion_text_token_price": 150000,
            "cached_prompt_text_token_price": 7500, "prompt_image_token_price": 30000,
            "search_price": 0,
            "capabilities": {"reasoning_effort": ["low", "high"], "default_reasoning_effort": "low"},
            "fingerprint": "fp_1"
        }]});
        let m = &parse_models(&v).unwrap().unwrap()[0];
        assert_eq!(m.model_id, "grok-4");
        let p = m.pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 3.0).abs() < 1e-9);
        assert!((p.output_per_mtok - 15.0).abs() < 1e-9);
        assert_eq!(m.capabilities.vision, Support::Yes);
        assert_eq!(m.capabilities.reasoning, Support::Yes);
        assert_eq!(m.context_window, None);
    }

    #[test]
    fn plain_models_list_is_generic() {
        let v = json!({"data": [{"id": "grok-4", "context_length": 256000}]});
        assert!(parse_models(&v).is_none());
    }

    #[test]
    fn max_tokens_moves_to_max_completion_tokens() {
        let mut b = json!({"model": "grok-4", "max_tokens": 100});
        adjust_request("grok-4", &mut b);
        assert_eq!(b, json!({"model": "grok-4", "max_completion_tokens": 100}));
        let mut b = json!({"max_tokens": 100, "max_completion_tokens": 50});
        adjust_request("grok-4", &mut b);
        assert_eq!(b, json!({"max_completion_tokens": 50}));
    }
}
