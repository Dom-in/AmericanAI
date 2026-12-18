//! Baidu Qianfan (ERNIE) V2 profile (tracker GW-7, GW-11).
//!
//! Source for every fact here: `docs/integrations/providers/baidu-qianfan.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// `/v2/models` prices are "in CNY (元) per 1K tokens (fixed string or tiered
/// array)" (doc: "Model discovery"). Not USD, so `usd_per_million` returns
/// `None` and no USD price is stored.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerThousandTokens,
    currency: PriceCurrency::Cny,
};

/// Error JSON has `code`, `message`, `type` (doc: "OpenAI compatibility");
/// whether they sit at the top level or under `error` is not stated, so both
/// are read. Codes from the doc's error table and "FailureClass mapping":
/// - 401 `invalid_model` → ModelNotFound ("Model not found" is HTTP 401;
///   mapping it to Auth would take the whole account offline).
/// - 403 `account_overdue` → QuotaExhausted; 403 `model_offline` →
///   ModelNotFound; 403 `*_unsafe` → InvalidRequest.
/// - 400 `tokens_too_long` / `characters_too_long`, or the message "Prompt
///   tokens too long" → ContextTooLong.
/// - 429 `*_quota_exceeded` / type `quota_exceeded` (Coding Plan windows) →
///   QuotaExhausted; 429 `*rate_limit_exceeded` → RateLimited.
///
/// `invalid_iam_token`, `invalid_appid` (401 → Auth) and 500 fit the generic
/// rules.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let msg = || truncate(body, 400);
    let (code, kind) = code_and_type(body);
    let code = code.as_deref().unwrap_or("");
    match status {
        _ if code == "invalid_model" || code == "model_offline" => {
            Some(ProviderError::ModelNotFound(msg()))
        }
        _ if code == "account_overdue" => Some(ProviderError::QuotaExhausted(msg())),
        _ if code.ends_with("_unsafe") => Some(ProviderError::InvalidRequest(msg())),
        _ if code == "tokens_too_long" || code == "characters_too_long" => {
            Some(ProviderError::ContextTooLong(msg()))
        }
        400 if body.to_ascii_lowercase().contains("tokens too long") => {
            Some(ProviderError::ContextTooLong(msg()))
        }
        429 if code.ends_with("_quota_exceeded") || kind.as_deref() == Some("quota_exceeded") => {
            Some(ProviderError::QuotaExhausted(msg()))
        }
        429 if code.ends_with("rate_limit_exceeded") => {
            Some(ProviderError::RateLimited { retry_after })
        }
        _ => None,
    }
}

fn code_and_type(body: &str) -> (Option<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return (None, None);
    };
    let e = if v["error"].is_object() {
        &v["error"]
    } else {
        &v
    };
    let s = |k: &str| e[k].as_str().map(str::to_string);
    (s("code"), s("type"))
}

/// `GET /v2/models` (doc: "Model discovery"): `id`, `context_length`,
/// `max_completions_tokens`, `pricing` (CNY per 1K), `architecture.
/// input_modalities`, `features` tags. Prices stay out of the USD fields;
/// the raw entry, prices included, is kept in `details` and
/// [`listed_price_cny_per_1k`] reads the fixed ones. The list wrapper is not
/// stated, so `data[]` or a bare array is accepted.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array().or_else(|| json.as_array())?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let mut info = ModelInfo::basic(m["id"].as_str()?);
    info.context_window = m["context_length"].as_u64().map(|n| n as u32);
    info.max_output_tokens = m["max_completions_tokens"].as_u64().map(|n| n as u32);
    let caps = &mut info.capabilities;
    caps.streaming = Support::Yes;
    if let Some(f) = m["features"].as_array() {
        let has = |s: &str| f.iter().any(|x| x.as_str() == Some(s));
        caps.tools = Support::from_bool(has("function_call"));
        caps.structured_output = Support::from_bool(has("structured_output"));
    }
    if let Some(mods) = m["architecture"]["input_modalities"].as_array() {
        let has = |s: &str| mods.iter().any(|x| x.as_str() == Some(s));
        caps.vision = Support::from_bool(has("image"));
        caps.audio_input = Support::from_bool(has("audio"));
    }
    info.details = m.clone();
    Some(info)
}

/// Fixed (non-tiered) `pricing.prompt` / `pricing.completion` in CNY per 1K
/// tokens, for a catalogue that keeps the original currency. Tiered arrays
/// return `None`.
pub fn listed_price_cny_per_1k(model: &Value) -> Option<(f64, f64)> {
    let num = |v: &Value| {
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|n: &f64| n.is_finite() && *n >= 0.0)
    };
    let p = &model["pricing"];
    Some((num(&p["prompt"])?, num(&p["completion"])?))
}

/// The chat API accepts `tool_choice` `none`/`auto`/`required`/named and
/// `response_format` `text`/`json_object`/`json_schema` (doc: "OpenAI
/// compatibility"); nothing needs rewriting.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn err(code: &str, message: &str, kind: &str) -> String {
        json!({"error": {"code": code, "message": message, "type": kind}}).to_string()
    }

    #[test]
    fn invalid_model_on_401_is_not_auth() {
        let body = err(
            "invalid_model",
            "No permission to use the model",
            "invalid_request_error",
        );
        assert!(matches!(
            classify(401, &body, None),
            Some(ProviderError::ModelNotFound(_))
        ));
        let bad_token = err(
            "invalid_iam_token",
            "IAM Certification failed",
            "access_error",
        );
        assert_eq!(classify(401, &bad_token, None), None);
    }

    #[test]
    fn forbidden_codes() {
        assert!(matches!(
            classify(403, &err("account_overdue", "overdue", "x"), None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert!(matches!(
            classify(403, &err("model_offline", "offline", "x"), None),
            Some(ProviderError::ModelNotFound(_))
        ));
        assert!(matches!(
            classify(403, &err("user_setting_unsafe", "unsafe", "x"), None),
            Some(ProviderError::InvalidRequest(_))
        ));
    }

    #[test]
    fn too_long_is_context() {
        let body = err(
            "tokens_too_long",
            "Prompt tokens too long",
            "invalid_request_error",
        );
        assert!(matches!(
            classify(400, &body, None),
            Some(ProviderError::ContextTooLong(_))
        ));
        // Top-level shape and message-only match.
        let flat = json!({"id": "as-1", "code": "x", "message": "Prompt tokens too long"});
        assert!(matches!(
            classify(400, &flat.to_string(), None),
            Some(ProviderError::ContextTooLong(_))
        ));
    }

    #[test]
    fn rate_and_plan_quota() {
        let d = Some(Duration::from_secs(1));
        assert_eq!(
            classify(
                429,
                &err("tpm_rate_limit_exceeded", "tpm limit", "rate_limit"),
                d
            ),
            Some(ProviderError::RateLimited { retry_after: d })
        );
        let plan = err(
            "coding_plan_week_quota_exceeded",
            "weekly",
            "quota_exceeded",
        );
        assert!(matches!(
            classify(429, &plan, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
    }

    #[test]
    fn cny_prices_kept_out_of_usd() {
        let body = json!({"data": [{
            "id": "ernie-4.5-turbo-128k", "context_length": 131072,
            "max_completions_tokens": 12288,
            "pricing": {"prompt": "0.0008", "completion": "0.0032"},
            "architecture": {"modality": "text->text", "input_modalities": ["text"],
                             "output_modalities": ["text"]},
            "features": ["function_call", "structured_output", "prompt_caching"]
        }]});
        let models = parse_models(&body).unwrap().unwrap();
        let m = &models[0];
        assert_eq!(m.pricing, None);
        assert_eq!(m.context_window, Some(131072));
        assert_eq!(m.max_output_tokens, Some(12288));
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
        assert_eq!(listed_price_cny_per_1k(&m.details), Some((0.0008, 0.0032)));
        assert_eq!(PRICE.usd_per_million(0.0008), None);
        let tiered = json!({"pricing": {"prompt": [{"price": "0.004"}], "completion": "0.016"}});
        assert_eq!(listed_price_cny_per_1k(&tiered), None);
    }
}
