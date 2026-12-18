//! Tencent Hunyuan (TokenHub) profile (tracker GW-10).
//!
//! Source for every fact here: `docs/integrations/providers/tencent-hunyuan.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// `GET /v1/models` has "No context window, pricing or capability fields"
/// (doc: "Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Cny,
};

/// TokenHub error codes (doc: "Rate limits and usage info" table and
/// "FailureClass mapping"). `error.code` "may be an integer" rather than a
/// string, so both are accepted.
/// - 400004, 400005, 400006 (model not found / unsupported) → ModelNotFound.
/// - 400003 (input too long) → ContextTooLong; the message wording was not
///   checked, so only the code is matched.
/// - 403002 (key cannot access this model) → ModelNotFound, so one model does
///   not bench the account.
/// - 429001–429006 → RateLimited with `Retry-After` (seconds, sent on 429).
///
/// 401 (401001–401005) Auth, 402 (401007, 401008, 403004) QuotaExhausted,
/// other 403s Auth, 451 InvalidRequest and 5xx Server are the generic rules.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let code = error_code(body)?;
    let msg = || truncate(body, 400);
    match code {
        400004..=400006 | 403002 => Some(ProviderError::ModelNotFound(msg())),
        400003 => Some(ProviderError::ContextTooLong(msg())),
        429001..=429006 if status == 429 => Some(ProviderError::RateLimited { retry_after }),
        _ => None,
    }
}

/// `error.code` as a number, whether sent as `400004` or `"400004"`.
pub fn error_code(body: &str) -> Option<u64> {
    let v: Value = serde_json::from_str(body).ok()?;
    let c = &v["error"]["code"];
    c.as_u64().or_else(|| c.as_str()?.trim().parse().ok())
}

/// `GET /v1/models` returns `id`, `object`, `name` (display name), `created`,
/// `status`; "Models with `status: online` are usable", so others are
/// skipped (an entry with no `status` is kept).
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    Some(Ok(items
        .iter()
        .filter(|m| m["status"].as_str().is_none_or(|s| s == "online"))
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            if let Some(n) = m["name"].as_str() {
                info.display_name = n.to_string();
            }
            info.capabilities.streaming = Support::Yes;
            info.details = m.clone();
            Some(info)
        })
        .collect()))
}

/// `top_k`, `repetition_penalty`, `modalities`, `audio` "are silently
/// ignored" (doc: "OpenAI compatibility"); nothing is rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Error body fields from the doc: OpenAI shape plus `message_zh`,
    /// `source`, `upstream_code`, `request_id`.
    fn err(code: Value, message: &str) -> String {
        json!({"error": {"code": code, "message": message, "message_zh": "",
            "type": "invalid_request_error", "source": "tokenhub",
            "upstream_code": null, "request_id": "req-1"}})
        .to_string()
    }

    #[test]
    fn model_not_found_string_or_int() {
        for code in [json!("400004"), json!(400004)] {
            assert!(matches!(
                classify(400, &err(code, "model not found"), None),
                Some(ProviderError::ModelNotFound(_))
            ));
        }
        assert!(matches!(
            classify(400, &err(json!("400006"), "unsupported"), None),
            Some(ProviderError::ModelNotFound(_))
        ));
        assert!(matches!(
            classify(403, &err(json!("403002"), "no access to model"), None),
            Some(ProviderError::ModelNotFound(_))
        ));
    }

    #[test]
    fn input_too_long_by_code() {
        assert!(matches!(
            classify(400, &err(json!("400003"), "input exceeds limit"), None),
            Some(ProviderError::ContextTooLong(_))
        ));
    }

    #[test]
    fn rate_limits_honour_retry_after() {
        let d = Some(Duration::from_secs(7));
        for code in [json!(429003), json!("429006")] {
            assert_eq!(
                classify(429, &err(code, "TPM quota exceeded"), d),
                Some(ProviderError::RateLimited { retry_after: d })
            );
        }
    }

    #[test]
    fn generic_codes_fall_back() {
        assert_eq!(
            classify(401, &err(json!("401002"), "invalid key"), None),
            None
        );
        assert_eq!(
            classify(402, &err(json!("401008"), "free quota used"), None),
            None
        );
        assert_eq!(classify(500, "not json", None), None);
    }

    #[test]
    fn models_filtered_to_online() {
        let body = json!({"object": "list", "data": [
            {"id": "hy4", "object": "model", "name": "Hunyuan 4", "created": 1, "status": "online"},
            {"id": "hy3", "object": "model", "name": "Hunyuan 3", "created": 1, "status": "pre-offline"}
        ]});
        let models = parse_models(&body).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].display_name, "Hunyuan 4");
        assert_eq!(models[0].pricing, None);
    }
}
