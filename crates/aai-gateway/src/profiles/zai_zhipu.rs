//! Z.ai / Zhipu GLM profile (tracker GW-9, GW-11, GW-13).
//!
//! Source for every fact here: `docs/integrations/providers/zai-zhipu.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;

/// No list-models endpoint is documented on either platform (doc: "Model
/// discovery"), so there are no listed prices.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Business codes in `error.code` (doc: "Rate limits and usage info" table
/// and "FailureClass mapping"; "the HTTP status alone is not enough"):
/// - 1113 "Insufficient balance or no resource package" (HTTP 429) →
///   QuotaExhausted, not a retryable rate limit.
/// - 1308–1311, 1316–1321 (Coding Plan windows) → QuotaExhausted.
/// - 1302 rate limit, 1305 overloaded → RateLimited.
/// - 1211 unknown model (HTTP 400) → ModelNotFound.
/// - 1261 or the message "Prompt too long" → ContextTooLong.
/// - 1301 content filter → InvalidRequest.
///
/// Auth codes (1000, 1001, 1003, 1005, 1220) arrive as 401/403 and server
/// codes (1200, 1230, 1234) as 500; the generic rules fit those. 1313
/// (fair-use restriction) has no documented class and is left generic.
/// Streaming calls that end abnormally carry no code (reason in
/// `finish_reason`), which is outside `classify`.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let msg = || truncate(body, 400);
    match error_code(body) {
        Some(1113 | 1308..=1311 | 1316..=1321) => Some(ProviderError::QuotaExhausted(msg())),
        Some(1302 | 1305) => Some(ProviderError::RateLimited { retry_after }),
        Some(1211) => Some(ProviderError::ModelNotFound(msg())),
        Some(1261) => Some(ProviderError::ContextTooLong(msg())),
        Some(1301) => Some(ProviderError::InvalidRequest(msg())),
        _ if status == 400 && body.to_ascii_lowercase().contains("prompt too long") => {
            Some(ProviderError::ContextTooLong(msg()))
        }
        _ => None,
    }
}

/// `error.code` business code, sent as a string or a number.
pub fn error_code(body: &str) -> Option<u64> {
    let v: Value = serde_json::from_str(body).ok()?;
    let c = &v["error"]["code"];
    c.as_u64().or_else(|| c.as_str()?.trim().parse().ok())
}

/// No documented models endpoint: models are entered manually (GW-13).
pub fn parse_models(_json: &Value) -> Option<Result<Vec<crate::types::ModelInfo>, ProviderError>> {
    None
}

/// "`tool_choice` supports only `auto`" (doc: "OpenAI compatibility"). Any
/// other value is removed, which leaves the default `auto`; for `none` the
/// tools are removed as well, so the model still cannot call one.
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let Some(choice) = obj.get("tool_choice") else {
        return;
    };
    if choice.as_str() == Some("auto") {
        return;
    }
    if choice.as_str() == Some("none") {
        obj.remove("tools");
    }
    obj.remove("tool_choice");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn err(code: Value, message: &str) -> String {
        json!({"error": {"code": code, "message": message}}).to_string()
    }

    #[test]
    fn insufficient_balance_on_429_is_quota() {
        let body = err(
            json!("1113"),
            "Insufficient balance or no resource package. Please recharge.",
        );
        assert!(matches!(
            classify(429, &body, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert!(matches!(
            classify(429, &err(json!(1310), "Weekly limit reached"), None),
            Some(ProviderError::QuotaExhausted(_))
        ));
    }

    #[test]
    fn rate_limit_codes() {
        let d = Some(Duration::from_secs(2));
        assert_eq!(
            classify(
                429,
                &err(json!("1302"), "Rate limit reached for requests"),
                d
            ),
            Some(ProviderError::RateLimited { retry_after: d })
        );
        assert_eq!(
            classify(429, &err(json!("1305"), "Service overloaded"), None),
            Some(ProviderError::RateLimited { retry_after: None })
        );
    }

    #[test]
    fn model_and_context_codes() {
        assert!(matches!(
            classify(
                400,
                &err(json!("1211"), "Unknown Model, please check the model code."),
                None
            ),
            Some(ProviderError::ModelNotFound(_))
        ));
        assert!(matches!(
            classify(400, &err(json!("1261"), "Prompt too long"), None),
            Some(ProviderError::ContextTooLong(_))
        ));
        assert!(matches!(
            classify(400, r#"{"error":{"message":"Prompt too long"}}"#, None),
            Some(ProviderError::ContextTooLong(_))
        ));
        assert!(matches!(
            classify(400, &err(json!("1301"), "unsafe content"), None),
            Some(ProviderError::InvalidRequest(_))
        ));
    }

    #[test]
    fn auth_and_server_codes_fall_back() {
        assert_eq!(
            classify(401, &err(json!("1001"), "auth failed"), None),
            None
        );
        assert_eq!(
            classify(500, &err(json!("1234"), "network error"), None),
            None
        );
    }

    #[test]
    fn tool_choice_only_auto() {
        let mut body = json!({"tools": [{"type": "function"}], "tool_choice": "required"});
        adjust_request("glm-4.7", &mut body);
        assert!(body.get("tool_choice").is_none());
        assert!(body.get("tools").is_some());

        let mut none = json!({"tools": [{"type": "function"}], "tool_choice": "none"});
        adjust_request("glm-4.7", &mut none);
        assert!(none.get("tools").is_none() && none.get("tool_choice").is_none());

        let named = json!({"type": "function", "function": {"name": "f"}});
        let mut b = json!({"tools": [], "tool_choice": named});
        adjust_request("glm-4.7", &mut b);
        assert!(b.get("tool_choice").is_none());

        let mut auto = json!({"tool_choice": "auto"});
        adjust_request("glm-4.7", &mut auto);
        assert_eq!(auto["tool_choice"], "auto");
    }
}
