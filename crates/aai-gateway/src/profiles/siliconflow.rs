//! SiliconFlow profile (international `.com` and China `.cn`). Facts from
//! `docs/integrations/providers/siliconflow.md` (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// siliconflow.md "Model discovery": without a filter `/v1/models` also returns
/// image, audio and video models; the discovery call should append this
/// query (tracker GW-37). The items themselves carry no type field, so the
/// filter cannot be applied while parsing.
pub const MODELS_QUERY: &str = "sub_type=chat";

/// Unknown-model code in SiliconFlow's `{"code", "message", "data"}` body.
const MODEL_DOES_NOT_EXIST: i64 = 20012;

/// siliconflow.md "Rate limits and usage info" → error codes, and
/// "Integration notes" → error classification gaps (GW-37).
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    if status != 400 {
        // 401, 402 (arrears), 403 (real-name verification), 429, 500, 503/504
        // match the generic rules.
        return None;
    }
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["code"].as_i64());
    if code == Some(MODEL_DOES_NOT_EXIST) || body.contains("Model does not exist") {
        return Some(ProviderError::ModelNotFound(truncate(body, 400)));
    }
    None
}

/// siliconflow.md "Model discovery": items have only `id`, `object`,
/// `created`, `owned_by`; the generic parser fits.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// siliconflow.md "Model discovery" and "Pricing": no prices in the list; the
/// marketplace prices are CNY on the China platform.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Cny,
};

/// siliconflow.md "OpenAI compatibility": no field is documented as rejected.
/// `stream_options` is undocumented (accepted or rejected is unknown), so it
/// is left alone until verified on a live account.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn code_20012_is_model_not_found() {
        // Quoted from https://docs.siliconflow.com/en/faqs/error-code.
        let body = r#"{"code":20012,"message":"Model does not exist. Please check it carefully.","data":null}"#;
        let e = classify(400, body, None).unwrap();
        assert!(matches!(e, ProviderError::ModelNotFound(_)));
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
    }

    #[test]
    fn other_errors_use_generic_rules() {
        // Other 400 codes are not documented; any non-20012 body stays generic.
        let bad = "bad parameter";
        assert!(classify(400, bad, None).is_none());
        let limited = "Request was rejected due to rate limiting. If you want more, please contact contact@siliconflow.com";
        assert!(classify(429, limited, None).is_none());
        assert_eq!(
            ProviderError::from_http(429, limited, None).class(),
            FailureClass::Transient
        );
        assert_eq!(PRICE.usd_per_million(1.0), None);
        assert_eq!(MODELS_QUERY, "sub_type=chat");
    }
}
