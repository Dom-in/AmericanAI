//! SambaNova (SambaCloud) profile. Facts from
//! `docs/integrations/providers/sambanova.md` (checked 2026-12-18) and the
//! chat request schema at
//! https://docs.sambanova.ai/docs/api-reference/chat-completions/create-chat-based-completion.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// sambanova.md "Rate limits and usage info" → error codes, and "Integration
/// notes" → classification gaps (tracker GW-36). Codes appear either nested
/// (`error.code`) or flat (`error_code`), so the raw body is searched.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let has = |code: &str| body.contains(code);
    let msg = || truncate(body, 400);
    match status {
        // Every 429 is a rate limit, including `insufficient_quota` ("Rate
        // limit exceeded. Upgrade your plan for higher quota."). The generic
        // rule would bench the account as QuotaExhausted.
        429 => Some(ProviderError::RateLimited { retry_after }),
        400 if has("model_not_found") => Some(ProviderError::ModelNotFound(msg())),
        410 if has("model_deprecated") => Some(ProviderError::ModelNotFound(msg())),
        // No deployment for this model or plan: "retrying usually doesn't help",
        // so another model should be tried instead of retrying this one.
        503 if has("model_no_serving_capacity") || has("model_not_available") => Some(
            ProviderError::Unsupported(format!("SambaNova cannot serve this model now: {}", msg())),
        ),
        // 400 `context_length_exceeded` matches the generic "context_length"
        // check; 401, 402, 408, 500, 503 `maintenance`/`model_overloaded` and
        // other 400s (`unknown_parameter`) match the generic rules.
        _ => None,
    }
}

/// sambanova.md "Model discovery": `data[]` with `context_length` and
/// `pricing.prompt`/`completion` in USD per token, which the generic parser
/// already reads.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// sambanova.md "Model discovery": `pricing.prompt`/`completion` are USD per token.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// Top-level fields in the documented `ChatCompletionRequest` schema
/// (`additionalProperties: false`; anything else is 400 `unknown_parameter`).
const DOCUMENTED_FIELDS: &[&str] = &[
    "model",
    "messages",
    "max_tokens",
    "max_completion_tokens",
    "temperature",
    "top_p",
    "top_k",
    "presence_penalty",
    "frequency_penalty",
    "repetition_penalty",
    "stop",
    "stop_sequences",
    "stream",
    "stream_options",
    "response_format",
    "reasoning_effort",
    "tool_choice",
    "parallel_tool_calls",
    "tools",
    "chat_template_kwargs",
    "logprobs",
    "top_logprobs",
    "n",
    "logit_bias",
    "seed",
    "ignore_eos",
    "enable_queue_metrics",
    "user",
    "metadata",
    "service_tier",
    "store",
    "safety_identifier",
    "prompt_cache_key",
    "prompt_cache_options",
    "prompt_cache_retention",
    "prediction",
    "verbosity",
    "modalities",
    "audio",
    "web_search_options",
    "moderation",
    "min_p",
    "min_tokens",
    "functions",
    "function_call",
];

/// sambanova.md "OpenAI compatibility": send only documented fields.
/// - unknown top-level fields → 400; `stream_options` documents only
///   `include_usage`;
/// - `presence_penalty`/`frequency_penalty` accept only 0;
/// - `n > 1` with tools → 400;
/// - `logit_bias` support depends on the deployment (400 where unsupported).
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    obj.retain(|k, _| DOCUMENTED_FIELDS.contains(&k.as_str()));
    obj.remove("logit_bias");
    for key in ["presence_penalty", "frequency_penalty"] {
        if obj
            .get(key)
            .and_then(Value::as_f64)
            .is_some_and(|v| v != 0.0)
        {
            obj.remove(key);
        }
    }
    let has_tools = obj
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|t| !t.is_empty());
    if has_tools && obj.get("n").and_then(Value::as_u64).is_some_and(|n| n > 1) {
        obj.remove("n");
    }
    if let Some(so) = obj.get_mut("stream_options").and_then(Value::as_object_mut) {
        so.retain(|k, _| k == "include_usage");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn insufficient_quota_429_is_rate_limit() {
        let body = r#"{"error":{"message":"Rate limit exceeded. Upgrade your plan for higher quota.","code":"insufficient_quota"}}"#;
        let e = classify(429, body, Some(Duration::from_secs(7))).unwrap();
        assert_eq!(e.class(), FailureClass::Transient);
        assert_eq!(e.retry_after(), Some(Duration::from_secs(7)));
    }

    #[test]
    fn unknown_and_deprecated_models_try_another_model() {
        let nested = r#"{"error":{"message":"Model not found","code":"model_not_found"}}"#;
        assert!(matches!(
            classify(400, nested, None),
            Some(ProviderError::ModelNotFound(_))
        ));
        // Flat shape: error, error_type, error_param, error_code at top level.
        let flat = r#"{"error":"Model removed","error_type":"invalid_request_error","error_param":"model","error_code":"model_deprecated"}"#;
        assert_eq!(
            classify(410, flat, None).unwrap().class(),
            FailureClass::ModelIncompatible
        );
    }

    #[test]
    fn no_serving_capacity_is_model_incompatible() {
        let body =
            r#"{"error":{"message":"No serving capacity","code":"model_no_serving_capacity"}}"#;
        assert_eq!(
            classify(503, body, None).unwrap().class(),
            FailureClass::ModelIncompatible
        );
        let overloaded = r#"{"error":{"message":"busy","code":"model_overloaded"}}"#;
        assert!(classify(503, overloaded, None).is_none());
        let bad = r#"{"error":{"message":"x","code":"unknown_parameter"}}"#;
        assert!(classify(400, bad, None).is_none());
    }

    #[test]
    fn sends_only_documented_fields() {
        let mut b = json!({
            "model": "gpt-oss-120b", "messages": [], "max_tokens": 10,
            "context_length_exceeded_behavior": "error",
            "presence_penalty": 0.5, "frequency_penalty": 0,
            "n": 2, "tools": [{"type": "function"}], "logit_bias": {},
            "stream": true, "stream_options": {"include_usage": true, "chunk": 1}
        });
        adjust_request("gpt-oss-120b", &mut b);
        assert!(b.get("context_length_exceeded_behavior").is_none());
        assert!(b.get("presence_penalty").is_none());
        assert_eq!(b["frequency_penalty"], 0);
        assert!(b.get("n").is_none());
        assert!(b.get("logit_bias").is_none());
        assert_eq!(b["stream_options"], json!({"include_usage": true}));
        assert_eq!(b["max_tokens"], 10);
    }

    #[test]
    fn prices_are_per_token_usd() {
        let p = PRICE.usd_per_million(0.0000006).unwrap();
        assert!((p - 0.6).abs() < 1e-9);
        assert!(parse_models(&json!({"data": []})).is_none());
    }
}
