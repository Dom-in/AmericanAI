//! Together AI profile. Facts from `docs/integrations/providers/together-ai.md`
//! (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// together-ai.md "Rate limits and usage info" → error codes: 402 (balance at
/// cut-off), 401, 403, 429, 500/503/504/524, 529, 400 (incl. context), 404, 413.
/// All of them match the generic rules (402 → QuotaExhausted, 529 →
/// RateLimited, 403 → Auth). The docs say error `type`/`code` values are
/// Together-specific and to match on HTTP status, so no body codes are used.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// together-ai.md "Model discovery": the `/v1/models` response shape is
/// unconfirmed, so the generic parser (bare array or `{data:[...]}`) stays.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// together-ai.md "Model discovery": the pricing field names and units in the
/// API response are unconfirmed, so no price is stored from discovery.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// together-ai.md "OpenAI compatibility": `logit_bias` is unsupported on most
/// models. `context_length_exceeded_behavior` already defaults to `error`.
pub fn adjust_request(_model: &str, body: &mut Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.remove("logit_bias");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn generic_rules_cover_documented_codes() {
        assert!(classify(402, "", None).is_none());
        assert_eq!(
            ProviderError::from_http(402, "", None).class(),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            ProviderError::from_http(529, "Overloaded", None).class(),
            FailureClass::Transient
        );
    }

    #[test]
    fn strips_logit_bias_and_keeps_prices_unknown() {
        let mut b =
            json!({"model": "zai-org/GLM-5.3-Flash", "messages": [], "logit_bias": {"1": 5}});
        adjust_request("zai-org/GLM-5.3-Flash", &mut b);
        assert!(b.get("logit_bias").is_none());
        assert_eq!(PRICE.usd_per_million(0.2), None);
        assert!(parse_models(&json!([])).is_none());
    }
}
