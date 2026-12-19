//! Moonshot AI / Kimi profile (tracker GW-11).
//!
//! Source for every fact here: `docs/integrations/providers/moonshot-kimi.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};

/// `GET /v1/models` has "No pricing fields" (doc: "Model discovery"), and the
/// balance currency differs by site (USD international, CNY mainland).
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// `error.type` values from the doc's error table and "FailureClass
/// mapping":
/// - 400 "Input token length too long" → ContextTooLong (the generic
///   keywords miss this wording).
/// - 429 `exceeded_current_quota_error` → QuotaExhausted.
/// - 429 `rate_limit_reached_error`, `engine_overloaded_error` →
///   RateLimited (honour `Retry-After`).
///
/// 401/403 Auth, 404 `resource_not_found_error` ModelNotFound, 400
/// `content_filter` InvalidRequest and 5xx Server are the generic rules.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let msg = || truncate(body, 400);
    let kind = error_type(body);
    match (status, kind.as_deref()) {
        (400, _)
            if body
                .to_ascii_lowercase()
                .contains("input token length too long") =>
        {
            Some(ProviderError::ContextTooLong(msg()))
        }
        (429, Some("exceeded_current_quota_error")) => Some(ProviderError::QuotaExhausted(msg())),
        (429, Some("rate_limit_reached_error" | "engine_overloaded_error")) => {
            Some(ProviderError::RateLimited { retry_after })
        }
        _ => None,
    }
}

fn error_type(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    v["error"]["type"].as_str().map(str::to_string)
}

/// `GET /v1/models` items carry `id`, `object`, `created`, `owned_by`,
/// `context_length`, `supports_image_in`, `supports_video_in`,
/// `supports_reasoning`; no tool flag and no prices (doc: "Model
/// discovery"). Tools stay Unknown.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let mut info = ModelInfo::basic(m["id"].as_str()?);
    info.context_window = m["context_length"].as_u64().map(|n| n as u32);
    let flag = |k: &str| m[k].as_bool().map_or(Support::Unknown, Support::from_bool);
    let caps = &mut info.capabilities;
    caps.streaming = Support::Yes;
    caps.vision = flag("supports_image_in");
    caps.reasoning = flag("supports_reasoning");
    // Embeddings: "not offered (no endpoint in the overview)".
    caps.embeddings = Support::No;
    info.details = m.clone();
    Some(info)
}

/// `tool_choice` accepts `auto`, `none`, `required` or a named function
/// (doc: "Capabilities"); nothing documented as rejected.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn err(kind: &str, message: &str) -> String {
        json!({"error": {"type": kind, "message": message}}).to_string()
    }

    #[test]
    fn input_too_long_is_context() {
        let body = err("invalid_request_error", "Input token length too long");
        assert!(matches!(
            classify(400, &body, None),
            Some(ProviderError::ContextTooLong(_))
        ));
        assert_eq!(classify(400, &err("content_filter", "flagged"), None), None);
    }

    #[test]
    fn quota_vs_rate_limit_by_type() {
        assert!(matches!(
            classify(
                429,
                &err("exceeded_current_quota_error", "Your account is suspended"),
                None
            ),
            Some(ProviderError::QuotaExhausted(_))
        ));
        let d = Some(Duration::from_secs(1));
        for kind in ["rate_limit_reached_error", "engine_overloaded_error"] {
            assert_eq!(
                classify(429, &err(kind, "max RPM reached"), d),
                Some(ProviderError::RateLimited { retry_after: d })
            );
        }
        assert_eq!(classify(429, "slow down", None), None);
    }

    #[test]
    fn models_read_flags() {
        let body = json!({"object": "list", "data": [
            {"id": "kimi-k3", "object": "model", "created": 1, "owned_by": "moonshot",
             "context_length": 262144, "supports_image_in": true,
             "supports_video_in": true, "supports_reasoning": true},
            {"id": "moonshot-v1-8k", "object": "model", "context_length": 8192,
             "supports_image_in": false, "supports_reasoning": false}
        ]});
        let models = parse_models(&body).unwrap().unwrap();
        assert_eq!(models[0].context_window, Some(262144));
        assert_eq!(models[0].capabilities.vision, Support::Yes);
        assert_eq!(models[0].capabilities.reasoning, Support::Yes);
        assert_eq!(models[0].capabilities.tools, Support::Unknown);
        assert_eq!(models[1].capabilities.vision, Support::No);
        assert_eq!(models[1].pricing, None);
    }
}
