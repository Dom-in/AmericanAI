//! Hyperbolic profile. Facts from `docs/integrations/providers/hyperbolic.md`
//! (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// hyperbolic.md "Rate limits and usage info" → error codes (tracker GW-38).
/// 403 `inference_requires_pro` means the personal balance is below the $5
/// minimum: a funding problem, reported as QuotaExhausted rather than Auth.
/// 401 `api_key_*`, 402 `insufficient_balance`, 404, 429 and 5xx match the
/// generic rules. The 400 context-overflow wording is not documented, so it
/// stays with the generic phrase check.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    if status == 403 && body.contains("inference_requires_pro") {
        return Some(ProviderError::QuotaExhausted(format!(
            "Hyperbolic needs a balance of at least $5: {}",
            truncate(body, 400)
        )));
    }
    None
}

/// hyperbolic.md "Model discovery": `GET /models` returns only `id`, `object`,
/// `created`, `owned_by`, which the generic parser handles.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// hyperbolic.md "Model discovery": the list has no prices (they are only in
/// the docs tables and dashboard).
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// hyperbolic.md "OpenAI compatibility": other parameters "are passed to the
/// model", so nothing is documented as rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn requires_pro_403_is_quota() {
        // Flat 401/402/403 body: {"code": "...", "message": "..."}.
        let body = r#"{"code":"inference_requires_pro","message":"Inference requires a balance of at least $5"}"#;
        let e = classify(403, body, None).unwrap();
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
    }

    #[test]
    fn other_documented_errors_use_generic_rules() {
        let paid = r#"{"code":"insufficient_balance","message":"Insufficient balance"}"#;
        assert!(classify(402, paid, None).is_none());
        assert!(matches!(
            ProviderError::from_http(402, paid, None),
            ProviderError::QuotaExhausted(_)
        ));
        let missing = r#"{"code":"api_key_invalid","message":"Invalid API key"}"#;
        assert!(classify(401, missing, None).is_none());
        let not_found = r#"{"message":"Model not found","type":"Not Found","code":404}"#;
        assert!(classify(404, not_found, None).is_none());
        assert_eq!(
            ProviderError::from_http(404, not_found, None).class(),
            FailureClass::ModelIncompatible
        );
        assert_eq!(PRICE.usd_per_million(1.0), None);
    }
}
