//! AI21 Labs (Jamba) profile. Facts from `docs/integrations/providers/ai21.md`.
//!
//! - Errors: "Rate limits and usage info" lists 401, 403, 422, 429, 500 and
//!   503 with no documented body shape. The generic status rules already
//!   give the recommended mapping, and the error for an expired trial or
//!   exhausted credit is undocumented, so `classify` adds nothing.
//! - Models: no list endpoint is documented ("Model discovery"); models are
//!   added manually.
//! - Requests: `max_tokens` is capped at 4096 for Jamba ("OpenAI
//!   compatibility", from a search summary of the API reference).
//! - Not handled here: "Streaming cannot be combined with `tools`". Turning a
//!   streamed request into a non-streamed one changes the response format,
//!   so that fallback belongs to the adapter, not to a body rewrite.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::ModelInfo;

/// "Pricing and free tier": USD per 1M tokens (Jamba Mini $0.2/$0.4, Jamba
/// Large $2/$8). There is no model list to read prices from.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

/// Documented Jamba output cap.
const MAX_TOKENS_CAP: u64 = 4096;

/// Generic rules match every documented status.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// No models endpoint is documented.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// Clamp `max_tokens` to the documented 4096 cap.
pub fn adjust_request(_model: &str, body: &mut Value) {
    if let Some(n) = body["max_tokens"].as_u64()
        && n > MAX_TOKENS_CAP
    {
        body["max_tokens"] = MAX_TOKENS_CAP.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn documented_statuses_use_generic_rules() {
        for (status, class) in [
            (401, FailureClass::AccountUnavailable),
            (403, FailureClass::AccountUnavailable),
            (422, FailureClass::Fatal),
            (429, FailureClass::Transient),
            (500, FailureClass::Transient),
            (503, FailureClass::Transient),
        ] {
            assert_eq!(classify(status, "", None), None);
            assert_eq!(ProviderError::from_http(status, "", None).class(), class);
        }
    }

    #[test]
    fn clamps_max_tokens() {
        let mut b = json!({"model": "jamba-large", "max_tokens": 8000});
        adjust_request("jamba-large", &mut b);
        assert_eq!(b["max_tokens"], 4096);
        let mut b = json!({"model": "jamba-mini", "max_tokens": 1000});
        adjust_request("jamba-mini", &mut b);
        assert_eq!(b["max_tokens"], 1000);
        let mut b = json!({"model": "jamba-mini"});
        adjust_request("jamba-mini", &mut b);
        assert!(b.get("max_tokens").is_none());
    }

    #[test]
    fn price_is_usd_per_million() {
        assert_eq!(PRICE.usd_per_million(0.2), Some(0.2));
    }
}
