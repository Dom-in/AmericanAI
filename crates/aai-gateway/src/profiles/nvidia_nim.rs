//! NVIDIA NIM profile (hosted `integrate.api.nvidia.com` and self-hosted).
//! Facts from `docs/integrations/providers/nvidia-nim.md` (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// nvidia-nim.md "OpenAI compatibility" and "Rate limits and usage info"
/// (tracker GW-32).
pub fn classify(status: u16, _body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // Hosted: 202 "result pending", polled with the `NVCF-REQID` header. The
        // polling URL is not documented, so the response cannot be completed:
        // report it as unsupported for this model instead of decoding an empty
        // body as a success.
        202 => Some(ProviderError::Unsupported(
            "NVIDIA returned 202 (result pending); polling is not documented, so this model cannot be used synchronously".into(),
        )),
        // 422 (validation failed, problem-JSON body with `detail`) and 500 match
        // the generic rules, which also search `detail` for context-length text.
        // 401/402/403/429 are not documented for NVIDIA; generic rules apply.
        _ => None,
    }
}

/// nvidia-nim.md "Model discovery": `/v1/models` exists but its fields are
/// unconfirmed (hosted), and self-hosted `max_model_len` is unconfirmed but
/// already read by the generic parser.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// nvidia-nim.md "Model discovery": no pricing is exposed (hosted is a trial,
/// self-hosted runs on the user's hardware).
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Fields in the hosted DeepSeek-V4-Flash schema, which has
/// `additionalProperties: false` (nvidia-nim.md "OpenAI compatibility").
/// `tools`/`tool_choice` appear in its example snippets, so they are kept.
const DEEPSEEK_V4_FLASH_FIELDS: &[&str] = &[
    "messages",
    "model",
    "temperature",
    "top_p",
    "max_tokens",
    "reasoning_effort",
    "seed",
    "stream",
    "tools",
    "tool_choice",
];

/// nvidia-nim.md "OpenAI compatibility": per-model schemas are strict. Only the
/// one schema the docs quote is enforced; other models are left as they are.
pub fn adjust_request(model: &str, body: &mut Value) {
    if model != "deepseek-ai/deepseek-v4-flash" {
        return;
    }
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    if let Some(v) = obj.remove("max_completion_tokens") {
        obj.entry("max_tokens").or_insert(v);
    }
    obj.retain(|k, _| DEEPSEEK_V4_FLASH_FIELDS.contains(&k.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn pending_202_is_not_success() {
        let e = classify(202, "", None).unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
    }

    #[test]
    fn problem_json_uses_generic_rules() {
        // Hosted error body: {type, title, status, detail, instance, requestId}.
        let body = r#"{"type":"about:blank","title":"Unprocessable Entity","status":422,"detail":"Validation failed","instance":"/v2/nvcf/pexec/functions/x","requestId":"r"}"#;
        assert!(classify(422, body, None).is_none());
        assert_eq!(
            ProviderError::from_http(422, body, None).class(),
            FailureClass::Fatal
        );
    }

    #[test]
    fn strict_schema_model_gets_only_listed_fields() {
        let mut b = json!({"model": "deepseek-ai/deepseek-v4-flash", "messages": [],
            "max_completion_tokens": 100, "stream": true,
            "stream_options": {"include_usage": true}, "response_format": {"type": "json_schema"}});
        adjust_request("deepseek-ai/deepseek-v4-flash", &mut b);
        assert_eq!(b["max_tokens"], 100);
        assert!(b.get("stream_options").is_none());
        assert!(b.get("response_format").is_none());
        assert_eq!(b["stream"], true);

        let mut other = json!({"model": "x", "stream_options": {"include_usage": true}});
        adjust_request("x", &mut other);
        assert!(other.get("stream_options").is_some());
        assert_eq!(PRICE.usd_per_million(1.0), None);
        assert!(parse_models(&json!({"data": []})).is_none());
    }
}
