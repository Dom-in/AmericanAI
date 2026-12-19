//! Groq profile. Facts from `docs/integrations/providers/groq.md` (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// groq.md "Rate limits and usage info" → error codes, and "Integration notes"
/// → FailureClass mapping (tracker GW-29).
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // Spend limit reached: 400 with code `blocked_api_access`, for every key
        // in the organization. The generic rule would call it InvalidRequest.
        400 if body.contains("blocked_api_access") => Some(ProviderError::QuotaExhausted(format!(
            "Groq spend limit reached: {}",
            truncate(body, 400)
        ))),
        // 498 is Groq's custom "Flex tier at capacity" code: an outage, not a bad
        // request. Groq does not charge for it.
        498 => Some(ProviderError::Server {
            status,
            message: truncate(body, 400),
        }),
        // 422 is described as retryable, but the docs do not say how often it is
        // a real request error, so the generic rule (InvalidRequest) stays.
        _ => None,
    }
}

/// groq.md "Model discovery": `{data:[...]}` with `context_window`, which the
/// generic parser already reads. No prices in the list.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// groq.md "Model discovery": the list has no pricing fields; prices are only
/// in the docs table.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// groq.md "OpenAI compatibility":
/// - `logprobs`, `logit_bias`, `top_logprobs` and `messages[].name` return 400.
/// - `response_format: json_schema` cannot be combined with streaming or with
///   tools (400). The schema is dropped in that case; `json_object` is not
///   substituted because its behaviour with streaming or tools is not documented.
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    for key in ["logprobs", "logit_bias", "top_logprobs"] {
        obj.remove(key);
    }
    if let Some(messages) = obj.get_mut("messages").and_then(Value::as_array_mut) {
        for m in messages {
            if let Some(m) = m.as_object_mut() {
                m.remove("name");
            }
        }
    }
    let is_json_schema =
        obj.get("response_format").and_then(|r| r["type"].as_str()) == Some("json_schema");
    let streaming = obj.get("stream").and_then(Value::as_bool) == Some(true);
    let has_tools = obj
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|t| !t.is_empty());
    if is_json_schema && (streaming || has_tools) {
        obj.remove("response_format");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn spend_limit_is_quota_not_fatal() {
        // groq.md: error body `{"error":{"message":..., "type":...}}`, spend
        // limit is 400 with code `blocked_api_access`.
        let body = r#"{"error":{"message":"Organization has been restricted.","type":"invalid_request_error","code":"blocked_api_access"}}"#;
        let e = classify(400, body, None).unwrap();
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
    }

    #[test]
    fn flex_capacity_498_is_transient() {
        let e = classify(
            498,
            r#"{"error":{"message":"capacity","type":"server_error"}}"#,
            None,
        )
        .unwrap();
        assert_eq!(e.class(), FailureClass::Transient);
    }

    #[test]
    fn other_errors_use_generic_rules() {
        assert!(classify(400, r#"{"error":{"message":"bad","type":"x"}}"#, None).is_none());
        assert!(classify(429, "", None).is_none());
        assert!(classify(401, "", None).is_none());
    }

    #[test]
    fn json_schema_dropped_with_stream_or_tools() {
        let mut body = json!({
            "model": "m", "messages": [{"role": "user", "content": "hi", "name": "bob"}],
            "stream": true, "logit_bias": {},
            "response_format": {"type": "json_schema", "json_schema": {}}
        });
        adjust_request("m", &mut body);
        assert!(body.get("response_format").is_none());
        assert!(body.get("logit_bias").is_none());
        assert!(body["messages"][0].get("name").is_none());

        let mut body = json!({"model": "m", "messages": [], "tools": [{"type": "function"}],
            "response_format": {"type": "json_schema"}});
        adjust_request("m", &mut body);
        assert!(body.get("response_format").is_none());
    }

    #[test]
    fn json_schema_kept_without_stream_or_tools() {
        let mut body =
            json!({"model": "m", "messages": [], "response_format": {"type": "json_schema"}});
        adjust_request("m", &mut body);
        assert!(body.get("response_format").is_some());
        assert_eq!(PRICE.usd_per_million(1.0), None);
        assert!(parse_models(&json!({"data": []})).is_none());
    }
}
