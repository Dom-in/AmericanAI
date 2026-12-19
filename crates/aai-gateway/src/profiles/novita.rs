//! Novita AI profile. Facts from `docs/integrations/providers/novita.md`
//! (checked 2026-12-18).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// novita.md "Rate limits and usage info" → LLM error codes (tracker GW-38).
/// Insufficient balance is 403 `NOT_ENOUGH_BALANCE`, which the generic rule
/// calls Auth; it is reported as QuotaExhausted so the health message says
/// "add credit" rather than "fix your key". 403 `INVALID_API_KEY`, 401
/// `FAILED_TO_AUTH`, 429 `RATE_LIMIT_EXCEEDED`/`TOKEN_LIMIT_EXCEEDED` and 503
/// `SERVICE_NOT_AVAILABLE` all match the generic rules.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    if status == 403 && body.contains("NOT_ENOUGH_BALANCE") {
        return Some(ProviderError::QuotaExhausted(format!(
            "Novita balance is too low: {}",
            truncate(body, 400)
        )));
    }
    None
}

/// novita.md "Model discovery": `GET /openai/v1/models` returns `{"data":[...]}`
/// with `id`, `title`, `description`, `context_size`,
/// `input_token_price_per_m` and `output_token_price_per_m`. The generic
/// parser does not know `context_size`, so it would be lost.
/// No modality, tool or reasoning flags are returned.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    Some(Ok(items
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let mut info = ModelInfo::basic(id);
            if let Some(t) = m["title"].as_str().filter(|t| !t.is_empty()) {
                info.display_name = t.to_string();
            }
            info.context_window = m["context_size"].as_u64().map(|n| n as u32);
            info.capabilities.streaming = Support::Yes;
            // Prices: unit undocumented (GW-41), never converted; see PRICE.
            // They stay visible in `details`.
            info.details = m.clone();
            Some(info)
        })
        .collect()))
}

/// novita.md "Model discovery": the unit of `*_price_per_m` integers is not
/// stated (1/10000 USD is only an inference from the balance API). GW-41.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// novita.md "OpenAI compatibility": no request field is documented as
/// rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn low_balance_403_is_quota_not_auth() {
        // novita.md: 403 with code `NOT_ENOUGH_BALANCE`. The surrounding JSON
        // shape is not documented; only the code is matched.
        let e = classify(403, r#"{"code":403,"reason":"NOT_ENOUGH_BALANCE"}"#, None).unwrap();
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
    }

    #[test]
    fn missing_key_403_stays_auth() {
        let body = r#"{"code":403,"reason":"INVALID_API_KEY","message":"API Key not provided"}"#;
        assert!(classify(403, body, None).is_none());
        assert!(matches!(
            ProviderError::from_http(403, body, None),
            ProviderError::Auth(_)
        ));
        assert!(classify(429, "RATE_LIMIT_EXCEEDED", None).is_none());
    }

    #[test]
    fn reads_context_size_and_leaves_price_unknown() {
        let v = json!({"data": [{
            "id": "deepseek/deepseek-v4.1-flash", "object": "model", "created": 1,
            "title": "DeepSeek V4.1 Flash", "description": "d",
            "context_size": 163840,
            "input_token_price_per_m": 3000, "output_token_price_per_m": 12000
        }]});
        let m = &parse_models(&v).unwrap().unwrap()[0];
        assert_eq!(m.display_name, "DeepSeek V4.1 Flash");
        assert_eq!(m.context_window, Some(163840));
        assert!(m.pricing.is_none());
        assert_eq!(PRICE.usd_per_million(3000.0), None);
    }
}
