//! OpenRouter profile (tracker GW-5).
//!
//! Source for every fact here: `docs/integrations/providers/openrouter.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;

/// "Prices in the API are USD per token, as strings" (doc: "Pricing and free
/// tier"). The generic `openai_compat` parser already reads them correctly.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// OpenRouter-specific HTTP error rules (doc: "Rate limits and usage info").
/// Error body: `{"error": {"code": <number>, "message": "...", "metadata": {...}}}`
/// (doc: "OpenAI compatibility").
///
/// Not handled here, left to the generic rules:
/// - 403 moderation / guardrail blocks: the doc names them but documents no
///   field that tells them apart from a permission error.
/// - The `:free` daily cap: the 429 body is not documented as different from
///   an ordinary rate limit, so it is detected from headers or `GET /key`
///   with [`free_daily_cap`] and [`free_cap_exhausted`].
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let v: Value = serde_json::from_str(body).ok()?;
    let err = &v["error"];
    let meta = &err["metadata"];
    // `reason` and `resets_at` are named without a location in the doc; read
    // them from `metadata` (where `limit_source` is documented) or `error`.
    let field = |k: &str| meta.get(k).or_else(|| err.get(k)).filter(|x| !x.is_null());
    match status {
        // "Exception: error.metadata.limit_source == openrouter_in_flight_budget
        // is transient (wait for Retry-After)".
        402 if meta["limit_source"] == "openrouter_in_flight_budget" => {
            Some(ProviderError::RateLimited { retry_after })
        }
        // "reason: weight_exceeds_budget means this single request is too large".
        402 if field("reason").and_then(Value::as_str) == Some("weight_exceeds_budget") => {
            Some(ProviderError::InvalidRequest(truncate(body, 400)))
        }
        // "403 ... or a key/workspace budget (wait until resets_at)".
        403 if field("resets_at").is_some() => {
            Some(ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        _ => None,
    }
}

/// Classify an `error` object found inside an HTTP 200 body or an SSE chunk
/// ("Errors can arrive with HTTP 200 ... the final chunk carries a top-level
/// `error` object (for example `{"code":502,...}`) and a choice with
/// `finish_reason: "error"`"). The real status is `error.code`; it is run
/// through [`classify`] and then the generic rules. Returns `None` when the
/// value carries no `error` object. A code that is not an HTTP error status
/// keeps today's behaviour (treated as 500).
pub fn classify_body_error(v: &Value, retry_after: Option<Duration>) -> Option<ProviderError> {
    let err = v.get("error").filter(|e| e.is_object())?;
    let status = err["code"]
        .as_u64()
        .or_else(|| err["code"].as_str()?.parse().ok())
        .filter(|c| (400..=599).contains(c))
        .map_or(500, |c| c as u16);
    let body = v.to_string();
    Some(
        classify(status, &body, retry_after)
            .unwrap_or_else(|| ProviderError::from_http(status, &body, retry_after)),
    )
}

/// The `:free` daily cap: "for `:free` models this [429] also covers the
/// exhausted daily cap", which back-off does not cure until the next UTC day
/// (doc: "Integration notes", "Free-model cap"). Call with the value of the
/// `X-RateLimit-Remaining` header (exact name unconfirmed in the doc).
pub fn free_daily_cap(
    model: &str,
    status: u16,
    rate_limit_remaining: Option<u64>,
) -> Option<ProviderError> {
    (status == 429 && model.ends_with(":free") && rate_limit_remaining == Some(0)).then(|| {
        ProviderError::QuotaExhausted(format!(
            "OpenRouter free-model daily request cap reached for {model}; resets next UTC day"
        ))
    })
}

/// True when `GET /api/v1/key` reports `free_model_daily_requests.remaining`
/// as 0 (doc: "Rate limits and usage info"). Accepts the fields at the top
/// level or under `data`.
pub fn free_cap_exhausted(key_info: &Value) -> bool {
    let counter = key_info
        .get("data")
        .unwrap_or(key_info)
        .get("free_model_daily_requests");
    counter.and_then(|c| c["remaining"].as_u64()) == Some(0)
}

/// The generic parser fits: it already reads `context_length`,
/// `top_provider.max_completion_tokens`, `pricing.prompt`/`completion` per
/// token, `supported_parameters` and `architecture.input_modalities`
/// (doc: "Integration notes", "Adapter").
pub fn parse_models(_json: &Value) -> Option<Result<Vec<crate::types::ModelInfo>, ProviderError>> {
    None
}

/// "Unsupported parameters are ignored, not rejected" (doc: "OpenAI
/// compatibility"), so nothing needs removing.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn in_flight_budget_402_is_transient() {
        let body = r#"{"error":{"code":402,"message":"In-flight budget reached","metadata":{"limit_source":"openrouter_in_flight_budget"}}}"#;
        let d = Some(Duration::from_secs(3));
        assert_eq!(
            classify(402, body, d),
            Some(ProviderError::RateLimited { retry_after: d })
        );
    }

    #[test]
    fn weight_exceeds_budget_is_invalid_request() {
        let body = r#"{"error":{"code":402,"message":"too large","metadata":{"reason":"weight_exceeds_budget"}}}"#;
        assert!(matches!(
            classify(402, body, None),
            Some(ProviderError::InvalidRequest(_))
        ));
    }

    #[test]
    fn plain_402_uses_generic_rule() {
        let body = r#"{"error":{"code":402,"message":"Insufficient credits"}}"#;
        assert_eq!(classify(402, body, None), None);
        assert!(matches!(
            ProviderError::from_http(402, body, None),
            ProviderError::QuotaExhausted(_)
        ));
    }

    #[test]
    fn budget_403_with_resets_at_is_quota() {
        let body = r#"{"error":{"code":403,"message":"Key budget reached","metadata":{"resets_at":"2026-12-19T00:00:00Z"}}}"#;
        assert!(matches!(
            classify(403, body, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(
            classify(403, r#"{"error":{"code":403,"message":"x"}}"#, None),
            None
        );
    }

    #[test]
    fn stream_error_chunk_uses_error_code() {
        // Final stream chunk shape from the streaming docs.
        let chunk = json!({
            "id": "gen-1", "object": "chat.completion.chunk",
            "error": {"code": 502, "message": "Provider returned error"},
            "choices": [{"index": 0, "delta": {"content": ""}, "finish_reason": "error"}]
        });
        assert!(matches!(
            classify_body_error(&chunk, None),
            Some(ProviderError::Server { status: 502, .. })
        ));
        let quota = json!({"error": {"code": 402, "message": "Insufficient credits"}});
        assert!(matches!(
            classify_body_error(&quota, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        let limited = json!({"error": {"code": 429, "message": "Rate limit exceeded"}});
        assert!(matches!(
            classify_body_error(&limited, None),
            Some(ProviderError::RateLimited { .. })
        ));
        assert_eq!(classify_body_error(&json!({"choices": []}), None), None);
    }

    #[test]
    fn free_cap_detection() {
        assert!(matches!(
            free_daily_cap("meta-llama/llama-3.3-70b-instruct:free", 429, Some(0)),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(free_daily_cap("openai/gpt-5", 429, Some(0)), None);
        assert_eq!(free_daily_cap("x:free", 429, Some(3)), None);
        let key = json!({"data": {"label": "k", "is_free_tier": false,
            "free_model_daily_requests": {"used": 50, "limit": 50, "remaining": 0}}});
        assert!(free_cap_exhausted(&key));
        let key = json!({"free_model_daily_requests": {"used": 1, "limit": 50, "remaining": 49}});
        assert!(!free_cap_exhausted(&key));
    }

    #[test]
    fn price_is_usd_per_token() {
        let p = PRICE.usd_per_million(0.000002).unwrap();
        assert!((p - 2.0).abs() < 1e-9);
    }
}
