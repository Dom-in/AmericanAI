//! Google Gemini profile. Facts from `docs/integrations/providers/gemini.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the
//!   "Integration notes" mapping (GW-24, GW-25). Where the codes sit in the
//!   JSON body (and whether the compat endpoint uses the same codes) is
//!   unconfirmed, so codes are matched anywhere in the body text.
//! - Models: the native `GET /v1beta/models` shape ("Model discovery") is
//!   parsed here; the compat `/v1beta/openai/models` list is OpenAI-shaped
//!   and left to the generic parser.
//! - Requests: `reasoning_effort: "none"` is dropped for Gemini 3 and 4
//!   ("OpenAI compatibility", "Integration notes").

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// Neither model list has price fields ("Model discovery"), and the pricing
/// page's unit was not recorded in the research: never store a price.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let lower = body.to_ascii_lowercase();
    match status {
        // Daily quota: `quota_exceeded`, "You have exceeded your daily quota".
        // Unavailable until midnight Pacific.
        429 if lower.contains("quota_exceeded") || lower.contains("daily quota") => {
            Some(ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        // Per-minute limits (`rate_limit_exceeded`, `too_many_requests`) may
        // say "quota" too; the generic keyword rule would bench the account.
        429 => Some(ProviderError::RateLimited { retry_after }),
        // Billing disabled / prerequisite: 400 `failed_precondition`.
        400 if lower.contains("failed_precondition") => {
            Some(ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        // 402 payment_required, 401/403, 404, 5xx: generic rules match.
        _ => None,
    }
}

/// Native list: `{"models": [{"name": "models/...", "inputTokenLimit": ...}]}`.
/// Only models that support `generateContent` are kept: the integration
/// notes say to filter out embedding-only and image models.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["models"].as_array()?;
    let models = items
        .iter()
        .filter(|m| {
            m["supportedGenerationMethods"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("generateContent")))
        })
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let id = name.strip_prefix("models/").unwrap_or(name);
            let mut info = ModelInfo::basic(id);
            if let Some(d) = m["displayName"].as_str() {
                info.display_name = d.to_string();
            }
            info.context_window = m["inputTokenLimit"].as_u64().map(|n| n as u32);
            info.max_output_tokens = m["outputTokenLimit"].as_u64().map(|n| n as u32);
            info.capabilities.streaming = Support::Yes;
            if let Some(t) = m["thinking"].as_bool() {
                info.capabilities.reasoning = Support::from_bool(t);
            }
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

/// Gemini 3 and 4 "cannot turn reasoning off", so `reasoning_effort: "none"`
/// is removed for them ("Do not send `reasoning_effort: \"none\"` to Gemini
/// 3/4 models"). On 2.5 models `"none"` disables thinking and is kept.
pub fn adjust_request(model: &str, body: &mut Value) {
    let base = model.rsplit('/').next().unwrap_or(model);
    let no_off_switch = base.starts_with("gemini-3") || base.starts_with("gemini-4");
    if no_off_switch
        && body["reasoning_effort"].as_str() == Some("none")
        && let Some(obj) = body.as_object_mut()
    {
        obj.remove("reasoning_effort");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn daily_quota_is_exhausted_but_rate_limit_is_transient() {
        // Codes and messages from the doc's error table; where the code sits
        // in the body is unconfirmed, so the placement here is illustrative.
        let daily = r#"{"error":{"code":429,"message":"You have exceeded your daily quota","status":"quota_exceeded"}}"#;
        assert_eq!(
            classify(429, daily, None).unwrap().class(),
            FailureClass::AccountUnavailable
        );
        let minute = r#"{"error":{"code":429,"message":"Quota exceeded for requests per minute","status":"rate_limit_exceeded"}}"#;
        assert_eq!(
            classify(429, minute, None),
            Some(ProviderError::RateLimited { retry_after: None })
        );
    }

    #[test]
    fn billing_disabled_is_quota_exhausted() {
        let b = r#"{"error":{"code":400,"status":"failed_precondition"}}"#;
        assert!(matches!(
            classify(400, b, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(
            classify(400, r#"{"error":{"status":"invalid_request"}}"#, None),
            None
        );
        assert_eq!(classify(402, "payment_required", None), None);
    }

    #[test]
    fn parses_native_model_list() {
        let v = json!({"models": [
            {"name": "models/gemini-2.5-flash", "baseModelId": "gemini-2.5-flash",
             "version": "001", "displayName": "Gemini 2.5 Flash",
             "inputTokenLimit": 1048576, "outputTokenLimit": 65536,
             "supportedGenerationMethods": ["generateContent", "countTokens"],
             "thinking": true},
            {"name": "models/gemini-embedding-001", "displayName": "Gemini Embedding",
             "inputTokenLimit": 2048, "outputTokenLimit": 1,
             "supportedGenerationMethods": ["embedContent"]}
        ]});
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.model_id, "gemini-2.5-flash");
        assert_eq!(m.display_name, "Gemini 2.5 Flash");
        assert_eq!(m.context_window, Some(1_048_576));
        assert_eq!(m.max_output_tokens, Some(65_536));
        assert_eq!(m.capabilities.reasoning, Support::Yes);
        assert!(m.pricing.is_none());
    }

    #[test]
    fn compat_list_is_left_to_generic_parser() {
        assert!(parse_models(&json!({"data": [{"id": "gemini-2.5-flash"}]})).is_none());
    }

    #[test]
    fn drops_reasoning_none_only_on_gemini_3_and_4() {
        let mut b = json!({"model": "gemini-3-pro", "reasoning_effort": "none"});
        adjust_request("gemini-3-pro", &mut b);
        assert!(b.get("reasoning_effort").is_none());
        let mut b = json!({"reasoning_effort": "none"});
        adjust_request("models/gemini-4-flash", &mut b);
        assert!(b.get("reasoning_effort").is_none());
        let mut b = json!({"reasoning_effort": "none"});
        adjust_request("gemini-2.5-flash", &mut b);
        assert_eq!(b["reasoning_effort"], "none");
        let mut b = json!({"reasoning_effort": "low"});
        adjust_request("gemini-3-pro", &mut b);
        assert_eq!(b["reasoning_effort"], "low");
    }
}
