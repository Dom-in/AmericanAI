//! Anthropic profile. Facts from `docs/integrations/providers/anthropic.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the
//!   "Integration notes" FailureClass mapping (GW-23). Body shape:
//!   `{"type":"error","error":{"type":...,"message":...,"details":{"error_code":...}},"request_id":...}`.
//! - Models: the native adapter (`providers/anthropic.rs`) already maps every
//!   documented `/v1/models` field (context, max output, image input,
//!   thinking, structured outputs), so `parse_models` defers to it.
//! - Requests: the sampling-parameter 400 on Claude 4.7+ (GW-22) is handled by
//!   the gateway core in `providers/anthropic.rs`, not here.
//! - `x-should-retry: false` needs headers, which `classify` does not see:
//!   the HTTP layer (`http.rs`) turns such a transient failure into one that
//!   is not retried.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;

/// "Pricing and free tier": prices are per million tokens (MTok), USD. The
/// model list carries no prices ("Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let v: Value = serde_json::from_str(body).ok()?;
    let err = &v["error"];
    let kind = err["type"].as_str().unwrap_or_default();
    let code = err["details"]["error_code"].as_str().unwrap_or_default();
    let message = err["message"].as_str().unwrap_or_default();
    match status {
        // Tier monthly spend cap: 429 with no retry-after, "fails until 00:00
        // UTC on the 1st of next month". The generic keyword rule misses it.
        429 if code == "enforced_spend_limit_reached" => {
            Some(ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        // Ordinary and ramp limits: retry after `retry-after`.
        429 if kind == "rate_limit_error" => Some(ProviderError::RateLimited { retry_after }),
        // The owner's own spend limit: 400 `invalid_request_error`, message
        // starts "You have reached your specified API usage limits" (or
        // "...specified workspace API usage limits").
        400 if kind == "invalid_request_error"
            && message.starts_with("You have reached your specified")
            && message.contains("usage limits") =>
        {
            Some(ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        // 401/403/402/404/413/500/504/529: the generic status rules match.
        _ => None,
    }
}

/// The native adapter's own parser already reads every documented field.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// Sampling parameters are handled in `providers/anthropic.rs` (GW-22).
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    fn body(kind: &str, message: &str, code: Option<&str>) -> String {
        let mut error = serde_json::json!({"type": kind, "message": message});
        if let Some(c) = code {
            error["details"] = serde_json::json!({"error_code": c});
        }
        serde_json::json!({"type": "error", "error": error, "request_id": "req_011"}).to_string()
    }

    #[test]
    fn tier_spend_cap_is_quota_exhausted() {
        let b = body(
            "rate_limit_error",
            "limit",
            Some("enforced_spend_limit_reached"),
        );
        let e = classify(429, &b, None).unwrap();
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
    }

    #[test]
    fn rate_and_ramp_limits_are_transient() {
        let ra = Some(Duration::from_secs(20));
        for code in [None, Some("ramp_limit_exceeded")] {
            let e = classify(429, &body("rate_limit_error", "slow", code), ra).unwrap();
            assert_eq!(e, ProviderError::RateLimited { retry_after: ra });
        }
    }

    #[test]
    fn owner_spend_limit_is_quota_exhausted() {
        for m in [
            "You have reached your specified API usage limits",
            "You have reached your specified workspace API usage limits",
        ] {
            let e = classify(400, &body("invalid_request_error", m, None), None).unwrap();
            assert!(matches!(e, ProviderError::QuotaExhausted(_)), "{m}");
        }
    }

    #[test]
    fn other_errors_use_generic_rules() {
        let not_workspace = body(
            "invalid_request_error",
            "This API key is not scoped to a workspace",
            None,
        );
        assert_eq!(classify(400, &not_workspace, None), None);
        assert_eq!(
            classify(529, &body("overloaded_error", "Overloaded", None), None),
            None
        );
        assert_eq!(
            classify(402, &body("billing_error", "billing", None), None),
            None
        );
        assert_eq!(classify(429, "not json", None), None);
    }
}
