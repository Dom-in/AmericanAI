//! Mistral profile. Facts from `docs/integrations/providers/mistral.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the
//!   "Integration notes" mapping (GW-25). Body:
//!   `{object:"error", message, type, param, code (4-digit string), raw_status_code}`;
//!   401 is `{"detail": "Invalid API Key"}`.
//! - Not handled here: free mode returns 429 `1300` with
//!   `x-ratelimit-limit-req-minute: 0`, which only the header tells apart from
//!   an ordinary rate limit. `classify` does not see headers, so that case
//!   needs the HTTP layer (it stays Transient here).
//! - Models: `/v1/models` has `max_context_length` and a `capabilities`
//!   object the generic parser ignores ("Model discovery").
//! - Requests: no rejected field is documented; nothing to adjust.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// The per-model price table was not fetched ("Pricing and free tier") and
/// the model list has no prices. Never store a price.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// `max_context_length` schema default; "treat as unreliable if exactly that".
const SCHEMA_DEFAULT_CONTEXT: u64 = 32_768;

fn code(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    match &v["code"] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let code = code(body)?;
    let msg = || truncate(body, 400);
    match (status, code.as_str()) {
        // Rate limit, and "Not enough capacity available" (3505, 3801).
        (429, "1300" | "3505" | "3801") => Some(ProviderError::RateLimited { retry_after }),
        // Free mode: keys work but requests fail "until you enable
        // pay-as-you-go". Spelled out so the health message says what to do.
        (402, "2314") => Some(ProviderError::QuotaExhausted(format!(
            "Mistral free mode has no API access; enable pay-as-you-go: {}",
            msg()
        ))),
        // 2308 out of credits (`billing_wallet_depleted`), 2300 monthly cap.
        (402, _) => Some(ProviderError::QuotaExhausted(msg())),
        // "Prompt <N> > <M> maximum context length".
        (400, "3059") => Some(ProviderError::ContextTooLong(msg())),
        _ => None,
    }
}

pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    let models = items
        .iter()
        // Skip embedding, OCR and moderation models: `completion_chat` false.
        .filter(|m| m["capabilities"]["completion_chat"].as_bool() != Some(false))
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            if let Some(n) = m["name"].as_str() {
                info.display_name = n.to_string();
            }
            info.context_window = m["max_context_length"]
                .as_u64()
                .filter(|n| *n != SCHEMA_DEFAULT_CONTEXT)
                .map(|n| n as u32);
            info.capabilities.streaming = Support::Yes;
            let caps = &m["capabilities"];
            let flag = |k: &str| caps[k].as_bool().map(Support::from_bool);
            if let Some(s) = flag("function_calling") {
                info.capabilities.tools = s;
            }
            if let Some(s) = flag("vision") {
                info.capabilities.vision = s;
            }
            if let Some(s) = flag("reasoning") {
                info.capabilities.reasoning = s;
            }
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

/// No rejected request fields are documented.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    fn err(status: u16, code: &str, kind: &str, message: &str) -> String {
        json!({"object": "error", "message": message, "type": kind, "param": null,
               "code": code, "raw_status_code": status})
        .to_string()
    }

    #[test]
    fn rate_and_capacity_limits_are_transient() {
        for c in ["1300", "3505", "3801"] {
            let e = classify(
                429,
                &err(429, c, "rate_limited", "Rate limit exceeded"),
                None,
            );
            assert_eq!(
                e,
                Some(ProviderError::RateLimited { retry_after: None }),
                "{c}"
            );
        }
    }

    #[test]
    fn payment_codes_are_quota_exhausted() {
        let free = classify(402, &err(402, "2314", "x", "subscription"), None).unwrap();
        assert!(free.to_string().contains("pay-as-you-go"));
        for c in ["2308", "2300"] {
            let e = classify(402, &err(402, c, "billing_wallet_depleted", "x"), None).unwrap();
            assert_eq!(e.class(), FailureClass::AccountUnavailable);
        }
    }

    #[test]
    fn context_code_is_context_too_long() {
        let b = err(
            400,
            "3059",
            "invalid_request",
            "Prompt 140000 > 131072 maximum context length",
        );
        assert!(matches!(
            classify(400, &b, None),
            Some(ProviderError::ContextTooLong(_))
        ));
    }

    #[test]
    fn detail_bodies_use_generic_rules() {
        assert_eq!(
            classify(401, r#"{"detail": "Invalid API Key"}"#, None),
            None
        );
        assert_eq!(
            classify(422, r#"{"detail": [{"loc": ["body"]}]}"#, None),
            None
        );
    }

    #[test]
    fn parses_capabilities_and_skips_non_chat() {
        // Field names from the doc's "Model discovery" section.
        let v = json!({"object": "list", "data": [
            {"id": "mistral-large-latest", "name": "Mistral Large", "type": "base",
             "max_context_length": 131072, "deprecation": null,
             "capabilities": {"completion_chat": true, "completion_fim": false,
                              "function_calling": true, "vision": true,
                              "reasoning": false, "embedding": false}},
            {"id": "mistral-embed", "max_context_length": 8192,
             "capabilities": {"completion_chat": false, "embedding": true}},
            {"id": "old-model", "max_context_length": 32768,
             "capabilities": {"completion_chat": true}}
        ]});
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 2);
        let l = &models[0];
        assert_eq!(l.display_name, "Mistral Large");
        assert_eq!(l.context_window, Some(131_072));
        assert_eq!(l.capabilities.tools, Support::Yes);
        assert_eq!(l.capabilities.vision, Support::Yes);
        assert_eq!(l.capabilities.reasoning, Support::No);
        assert_eq!(models[1].context_window, None);
        assert_eq!(models[1].capabilities.tools, Support::Unknown);
    }
}
