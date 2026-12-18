//! DeepSeek profile. Facts from `docs/integrations/providers/deepseek.md`.
//!
//! - Errors: "Rate limits and usage info" error table. 429 only ever means
//!   the request rate or concurrency limit; running out of balance is a
//!   separate 402 ("Insufficient Balance"), which the generic rules handle.
//! - Models: `GET /models` adds `max_output_tokens`, `input_modalities` and
//!   `effort`, which the generic parser does not read ("Model discovery",
//!   "Integration notes").
//! - Requests: `stream_options.include_usage` without `stream: true` returns
//!   400 ("OpenAI compatibility").
//! - Not handled: `response_format` lists only `text` and `json_object`, but
//!   no rejection of `json_schema` is documented, so it is not rewritten.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{ModelInfo, Support};

/// "Pricing and free tier": USD per 1M tokens (peak price; off-peak is half).
/// The model list carries no prices.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

pub fn classify(status: u16, _body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    // "429: Rate limit reached (too fast, or concurrency/QPS limit)". Never
    // a balance problem, whatever words the body uses.
    (status == 429).then_some(ProviderError::RateLimited { retry_after })
}

pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    let models = items
        .iter()
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            if let Some(n) = m["name"].as_str() {
                info.display_name = n.to_string();
            }
            // `context_window` is input + output.
            info.context_window = m["context_window"].as_u64().map(|n| n as u32);
            info.max_output_tokens = m["max_output_tokens"].as_u64().map(|n| n as u32);
            info.capabilities.streaming = Support::Yes;
            if let Some(mods) = m["input_modalities"].as_array() {
                info.capabilities.vision =
                    Support::from_bool(mods.iter().any(|x| x.as_str() == Some("image")));
            }
            if let Some(levels) = m["effort"]["supported_levels"].as_array() {
                info.capabilities.reasoning = Support::from_bool(!levels.is_empty());
            }
            // No explicit tool flag in the list: left unknown.
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

/// Drop `stream_options` from non-streaming requests (400 otherwise).
pub fn adjust_request(_model: &str, body: &mut Value) {
    let streaming = body["stream"].as_bool() == Some(true);
    if let (false, Some(obj)) = (streaming, body.as_object_mut()) {
        obj.remove("stream_options");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn every_429_is_a_rate_limit() {
        let ra = Some(Duration::from_secs(1));
        // A body that would trip the generic "quota" keyword is still a rate limit.
        let e = classify(
            429,
            r#"{"error":{"message":"Rate limit reached, QPS quota"}}"#,
            ra,
        );
        assert_eq!(e, Some(ProviderError::RateLimited { retry_after: ra }));
    }

    #[test]
    fn balance_and_others_use_generic_rules() {
        let body = r#"{"error":{"message":"Insufficient Balance"}}"#;
        assert_eq!(classify(402, body, None), None);
        assert_eq!(
            ProviderError::from_http(402, body, None).class(),
            FailureClass::AccountUnavailable
        );
        assert_eq!(classify(422, "{}", None), None);
    }

    #[test]
    fn parses_rich_model_fields() {
        // Field names from the doc's "Model discovery" section.
        let v = json!({"object": "list", "data": [
            {"id": "deepseek-flash", "object": "model", "owned_by": "deepseek",
             "name": "DeepSeek-V4.1-Flash-1214", "context_window": 1000000,
             "max_output_tokens": 384000, "input_modalities": ["text", "image"],
             "output_modalities": ["text"],
             "effort": {"supported_levels": ["none", "low", "high", "max"], "default_level": "high"},
             "api_capabilities": {"anthropic_messages": true}},
            {"id": "deepseek-v4-pro", "object": "model", "owned_by": "deepseek",
             "input_modalities": ["text"]}
        ]});
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 2);
        let f = &models[0];
        assert_eq!(f.display_name, "DeepSeek-V4.1-Flash-1214");
        assert_eq!(f.context_window, Some(1_000_000));
        assert_eq!(f.max_output_tokens, Some(384_000));
        assert_eq!(f.capabilities.vision, Support::Yes);
        assert_eq!(f.capabilities.reasoning, Support::Yes);
        assert_eq!(f.capabilities.tools, Support::Unknown);
        let p = &models[1];
        assert_eq!(p.capabilities.vision, Support::No);
        assert_eq!(p.capabilities.reasoning, Support::Unknown);
        assert_eq!(p.max_output_tokens, None);
    }

    #[test]
    fn stream_options_only_with_stream() {
        let mut b = json!({"stream_options": {"include_usage": true}});
        adjust_request("deepseek-flash", &mut b);
        assert!(b.get("stream_options").is_none());
        let mut b = json!({"stream": false, "stream_options": {"include_usage": true}});
        adjust_request("deepseek-flash", &mut b);
        assert!(b.get("stream_options").is_none());
        let mut b = json!({"stream": true, "stream_options": {"include_usage": true}});
        adjust_request("deepseek-flash", &mut b);
        assert_eq!(b["stream_options"]["include_usage"], true);
    }
}
