//! Azure AI Foundry / Azure OpenAI profile. Facts from
//! `docs/integrations/providers/azure-ai-foundry.md`.
//!
//! - Errors: "Rate limits and usage info" (429 kinds) and the
//!   "Integration notes" mapping (GW-24). Error body: `code`, `message`,
//!   `param`, `type`, `inner_error`.
//! - Retry hint: Azure sends `retry-after-ms` (milliseconds) on 429. This
//!   profile only sees the `retry_after` the caller parsed; the HTTP layer
//!   (`http/retry_hint.rs`) reads that header.
//! - Models: `/openai/v1/models` returns only `id`, `object`, `created`,
//!   `owned_by` ("Model discovery"); generic parser fits. Chat needs the
//!   user's deployment names, entered manually (GW-28).
//! - Requests: no rejected field is documented; nothing to adjust.
//! - Not documented: a spending-limited or disabled subscription error.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;

/// "Pricing and free tier": prices are rendered client-side and were not
/// readable, and the model list has none. Never store a price.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // All 429 kinds (rate limit, capacity throttling, temporary
        // adjustment) "are retryable". Azure calls TPM allocations "quota", so
        // the generic `quota` keyword rule must not bench the account.
        429 => Some(ProviderError::RateLimited { retry_after }),
        // A filtered prompt: 400 `code: content_filter`, `param: prompt`. A
        // per-request refusal, never an account problem.
        400 => {
            let v: Value = serde_json::from_str(body).ok()?;
            let code = v["error"]["code"].as_str().or(v["code"].as_str())?;
            (code == "content_filter").then(|| ProviderError::InvalidRequest(truncate(body, 400)))
        }
        // 401/403 Auth, 404 unknown deployment, 5xx: generic rules match.
        _ => None,
    }
}

/// Generic parser fits: no context, capability or price fields.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// No rejected request fields are documented.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn every_429_is_a_rate_limit() {
        let ra = Some(Duration::from_millis(1500));
        for msg in [
            // Message wording quoted from the doc ("Requests to ... have been
            // limited"); a 429 mentioning "quota" must stay a rate limit too.
            "Requests to the deployment have been limited",
            "Rate limit is exceeded",
            "The service is temporarily unable to process your request",
            "System is experiencing high demand",
            "quota",
        ] {
            let body = serde_json::json!({"error": {"code": "429", "message": msg}}).to_string();
            assert_eq!(
                classify(429, &body, ra),
                Some(ProviderError::RateLimited { retry_after: ra }),
                "{msg}"
            );
        }
    }

    #[test]
    fn content_filter_is_per_request() {
        let body = r#"{"error":{"code":"content_filter","message":"filtered","param":"prompt","type":null,"inner_error":null}}"#;
        let e = classify(400, body, None).unwrap();
        assert_eq!(e.class(), FailureClass::Fatal);
    }

    #[test]
    fn other_400s_use_generic_rules() {
        let body =
            r#"{"error":{"code":"context_length_exceeded","message":"maximum context length"}}"#;
        assert_eq!(classify(400, body, None), None);
        assert_eq!(classify(404, "{}", None), None);
    }
}
