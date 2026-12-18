//! IBM watsonx.ai profile. Facts from
//! `docs/integrations/providers/ibm-watsonx-ai.md` (checked 2026-12-18).
//!
//! Not handled here: the IAM token exchange and the required `project_id` /
//! `space_id` body field need per-account data and I/O, so they belong in the
//! adapter, not in this pure profile.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// ibm-watsonx-ai.md "Rate limits and usage info" → error codes: 429 with
/// `errors[].code: "rate_limit"`, 401, 403, 400, 404, 503 and 5xx. The generic
/// rules fit all of them (they search the raw body, which works on IBM's
/// `{"trace", "errors":[...]}` shape). A quota-exhausted code is not
/// documented, so nothing is special-cased.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// ibm-watsonx-ai.md "Model discovery": `GET /ml/v1/foundation_model_specs`
/// returns `resources[]` with `model_id`, `label`, `provider`,
/// `short_description`, `model_limits.max_sequence_length` (context window),
/// `limits.<plan>.max_output_tokens`, `tasks[]` and `lifecycle[]`.
/// Returns `None` for any other shape.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json.get("resources")?.as_array()?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let id = m["model_id"].as_str()?;
    let mut info = ModelInfo::basic(id);
    if let Some(l) = m["label"].as_str() {
        info.display_name = l.to_string();
    }
    info.context_window = m["model_limits"]["max_sequence_length"]
        .as_u64()
        .map(|n| n as u32);
    // `limits` is keyed by plan; the account's plan is not known here, so the
    // smallest documented output cap is used (safe on every plan).
    info.max_output_tokens = m["limits"].as_object().and_then(|plans| {
        plans
            .values()
            .filter_map(|p| p["max_output_tokens"].as_u64())
            .min()
            .map(|n| n as u32)
    });
    // ibm-watsonx-ai.md "Capabilities": streaming is supported on chat.
    // Tool and vision support are not explicit fields; the `tasks[]` and
    // `lifecycle[]` entry values are not listed in the docs, so they are kept in
    // `details` only and not used to filter.
    info.capabilities.streaming = Support::Yes;
    info.details = m.clone();
    Some(info)
}

/// ibm-watsonx-ai.md "Model discovery": `input_tier`/`output_tier` are billing
/// classes, not prices. No per-token price is returned.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// ibm-watsonx-ai.md "OpenAI compatibility": the chat endpoint accepts the
/// OpenAI-style fields our encoder sends; no field is documented as rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn parses_foundation_model_specs() {
        let v = json!({
            "total_count": 1,
            "resources": [{
                "model_id": "ibm/granite-4-h-small",
                "label": "granite-4-h-small",
                "provider": "IBM",
                "short_description": "Granite model",
                "input_tier": "class_1",
                "output_tier": "class_1",
                "model_limits": {"max_sequence_length": 131072},
                "limits": {
                    "lite": {"max_input_tokens": 8192, "max_output_tokens": 2048},
                    "v2-standard": {"max_output_tokens": 16384}
                },
                "tasks": [], "lifecycle": []
            }]
        });
        let models = parse_models(&v).unwrap().unwrap();
        let m = &models[0];
        assert_eq!(m.model_id, "ibm/granite-4-h-small");
        assert_eq!(m.context_window, Some(131072));
        assert_eq!(m.max_output_tokens, Some(2048));
        assert!(m.pricing.is_none());
    }

    #[test]
    fn ibm_error_body_classified_generically() {
        // IBM error shape: {"trace": "...", "errors": [{"code", "message", "more_info"}]}.
        let body = r#"{"trace":"t","errors":[{"code":"rate_limit","message":"Rate limit exceeded","more_info":"https://cloud.ibm.com/apidocs/watsonx-ai"}]}"#;
        assert!(classify(429, body, None).is_none());
        assert_eq!(
            ProviderError::from_http(429, body, None).class(),
            FailureClass::Transient
        );
        assert!(parse_models(&json!({"data": []})).is_none());
    }
}
