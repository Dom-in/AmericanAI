//! OpenAI profile. Facts from `docs/integrations/providers/openai.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the
//!   "Integration notes" FailureClass mapping (GW-25).
//! - Models: "Model discovery" says `/v1/models` returns only `id`, `object`,
//!   `created`, `owned_by` and `shutdown_date`; the generic parser covers it
//!   (it keeps the whole entry in `details`, including `shutdown_date`).
//! - Requests: no field the API rejects is documented; nothing to adjust.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;

/// "Pricing and free tier": prices are per 1M tokens in USD. The model list
/// itself carries no prices ("Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

/// Billing codes from the error table ("Rate limits and usage info"). All
/// arrive as HTTP 429; the docs say to "check `error.code` even when the
/// status is `429`".
const BILLING_CODES: &[&str] = &[
    "credit_balance_exhausted",
    "project_spend_limit_exceeded",
    "organization_spend_limit_exceeded",
    "api_key_spend_limit_exceeded",
    "organization_usage_limit_exceeded",
];

/// Rate-limit codes from the same table.
const RATE_CODES: &[&str] = &["rate_limit_exceeded", "slow_down"];

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    if status != 429 {
        // 401/403/404/500/503 and 400 context length: the generic rules match
        // the documented mapping.
        return None;
    }
    let v: Value = serde_json::from_str(body).ok()?;
    let err = &v["error"];
    let code = err["code"].as_str().unwrap_or_default();
    let kind = err["type"].as_str().unwrap_or_default();
    // Spend limits carry no "quota"/"credit" word when `type` is absent, so the
    // generic keyword rule would retry them as a rate limit (GW-25).
    if BILLING_CODES.contains(&code)
        || code.ends_with("_spend_limit_exceeded")
        || kind == "insufficient_quota"
    {
        return Some(ProviderError::QuotaExhausted(truncate(body, 400)));
    }
    if RATE_CODES.contains(&code) {
        return Some(ProviderError::RateLimited { retry_after });
    }
    None
}

/// Generic parser fits: no context, capability or price fields are returned.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// No rejected request fields are documented for OpenAI.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    fn err(code: &str, kind: &str) -> String {
        serde_json::json!({
            "error": {"message": "x", "type": kind, "param": null, "code": code}
        })
        .to_string()
    }

    #[test]
    fn spend_limits_are_quota_exhausted() {
        for code in BILLING_CODES {
            let e = classify(429, &err(code, "requests"), None).unwrap();
            assert_eq!(e.class(), FailureClass::AccountUnavailable, "{code}");
        }
    }

    #[test]
    fn insufficient_quota_type_is_quota_exhausted() {
        let e = classify(429, &err("", "insufficient_quota"), None).unwrap();
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
    }

    #[test]
    fn rate_limit_codes_are_transient() {
        let ra = Some(Duration::from_secs(3));
        for code in RATE_CODES {
            let e = classify(429, &err(code, "requests"), ra).unwrap();
            assert_eq!(e, ProviderError::RateLimited { retry_after: ra });
        }
    }

    #[test]
    fn other_statuses_use_generic_rules() {
        assert_eq!(classify(401, &err("invalid_api_key", ""), None), None);
        assert_eq!(classify(503, &err("server_is_overloaded", ""), None), None);
        assert_eq!(
            classify(429, "You are sending requests too quickly", None),
            None
        );
    }

    #[test]
    fn price_is_usd_per_million() {
        assert_eq!(PRICE.usd_per_million(0.02), Some(0.02));
    }
}
