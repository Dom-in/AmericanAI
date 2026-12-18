//! Cohere profile. Facts from `docs/integrations/providers/cohere.md`.
//!
//! - Errors: "Rate limits and usage info" error table. 499 is "request
//!   cancelled" and the notes class it Transient; the generic 4xx rule would
//!   make it Fatal. The trial monthly-cap error is not documented, so it is
//!   left to the generic rules.
//! - Models: the Compatibility API has no models list (GW-27). The native
//!   `GET https://api.cohere.com/v1/models` returns `models` (not `data`)
//!   with `name` and `context_length`; that shape is parsed here.
//! - Requests: the Compatibility API does not support `n`,
//!   `parallel_tool_calls` and several other OpenAI fields, and accepts
//!   `reasoning_effort` only as `none` or `high` ("OpenAI compatibility").

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// "Pricing and free tier": current Command/Embed prices were not listed in
/// the fetched pricing text, and the model list has none.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// "Unsupported: `store`, `metadata`, `logit_bias`, `top_logprobs`, `n`,
/// `modalities`, `prediction`, `audio`, `service_tier`, `parallel_tool_calls`."
const UNSUPPORTED: &[&str] = &[
    "store",
    "metadata",
    "logit_bias",
    "top_logprobs",
    "n",
    "modalities",
    "prediction",
    "audio",
    "service_tier",
    "parallel_tool_calls",
];

pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    // 499 request cancelled -> Transient. 400/401/402/404/429/500: generic.
    (status == 499).then(|| ProviderError::Server {
        status,
        message: truncate(body, 400),
    })
}

pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["models"].as_array()?;
    let models = items
        .iter()
        .filter(|m| m["is_deprecated"].as_bool() != Some(true))
        // The notes ask for chat models (`endpoint=chat`); when `endpoints`
        // is present, keep only those that list "chat".
        .filter(|m| {
            m["endpoints"]
                .as_array()
                .is_none_or(|e| e.iter().any(|x| x.as_str() == Some("chat")))
        })
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["name"].as_str()?);
            info.context_window = m["context_length"].as_u64().map(|n| n as u32);
            info.capabilities.streaming = Support::Yes;
            // `features` values are not enumerated in the docs: kept in details only.
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    for k in UNSUPPORTED {
        obj.remove(*k);
    }
    // "`medium` and `low` are not supported": drop anything but none/high
    // and let the model use its default.
    let effort_ok = match obj.get("reasoning_effort") {
        None => true,
        Some(v) => matches!(v.as_str(), Some("none" | "high")),
    };
    if !effort_ok {
        obj.remove("reasoning_effort");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn cancelled_is_transient() {
        let e = classify(499, r#"{"message":"request cancelled"}"#, None).unwrap();
        assert_eq!(e.class(), FailureClass::Transient);
    }

    #[test]
    fn trial_rate_limits_use_generic_rules() {
        for m in [
            "You are using a Trial key, which is limited to 40 API calls / minute",
            "trial token rate limit exceeded, limit is 100000 tokens per minute",
        ] {
            let body = json!({"message": m}).to_string();
            assert_eq!(classify(429, &body, None), None);
            assert_eq!(
                ProviderError::from_http(429, &body, None).class(),
                FailureClass::Transient
            );
        }
        let expired = r#"{"message":"Your API key has expired. Please create a production key"}"#;
        assert_eq!(classify(401, expired, None), None);
    }

    #[test]
    fn parses_native_models_list() {
        // Field names from the doc's "Model discovery" section.
        let v = json!({"models": [
            {"name": "command-a-03-2025", "is_deprecated": false,
             "endpoints": ["chat"], "finetuned": false, "context_length": 256000,
             "tokenizer_url": "https://example.invalid/tok.json",
             "default_endpoints": ["chat"], "features": ["tools"],
             "sampling_defaults": {}},
            {"name": "embed-v4.0", "endpoints": ["embed"], "context_length": 128000},
            {"name": "command-old", "is_deprecated": true, "endpoints": ["chat"]}
        ], "next_page_token": null});
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_id, "command-a-03-2025");
        assert_eq!(models[0].context_window, Some(256_000));
        assert!(parse_models(&json!({"data": []})).is_none());
    }

    #[test]
    fn strips_unsupported_fields() {
        let mut b = json!({"model": "command-a", "n": 1, "parallel_tool_calls": false,
                           "store": true, "service_tier": "auto", "temperature": 0.3,
                           "reasoning_effort": "medium"});
        adjust_request("command-a", &mut b);
        assert_eq!(b, json!({"model": "command-a", "temperature": 0.3}));
        let mut b = json!({"reasoning_effort": "high"});
        adjust_request("command-a", &mut b);
        assert_eq!(b["reasoning_effort"], "high");
    }
}
