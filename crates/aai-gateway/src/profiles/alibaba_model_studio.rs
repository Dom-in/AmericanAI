//! Alibaba Cloud Model Studio (DashScope / Qwen) profile (tracker GW-8).
//!
//! Source for every fact here: `docs/integrations/providers/alibaba-model-studio.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;

/// No models list is documented for `compatible-mode/v1` (doc: "Model
/// discovery"), so there are no listed prices to read.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Rules from the doc's error table and "FailureClass mapping":
/// - Every documented 429 is a rate or capacity limit (`Throttling.RateQuota`,
///   "Allocated quota exceeded", "You exceeded your current quota",
///   `Throttling.ResourceExhausted`, ...). Their "quota" wording would make
///   the generic rule take the account offline for a one-minute limit, so 429
///   → RateLimited. No billing code at 429 is documented.
/// - 403 `Arrearage`, `AllocationQuota.FreeTierOnly`, and `AccessDenied`
///   "free quota of the model is exhausted" → QuotaExhausted (same class as
///   the generic Auth, but the message no longer says "fix your key").
///
/// 401 `InvalidApiKey`, 404 `ModelNotFound`, 400 `context_length_exceeded`
/// (matched by "context_length") and 5xx fit the generic rules. The code is
/// read from `error.code` (OpenAI shape) or a top-level `code` (DashScope).
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        429 => Some(ProviderError::RateLimited { retry_after }),
        403 => {
            let code = error_code(body).unwrap_or_default();
            let free_quota =
                code == "AccessDenied" && body.to_ascii_lowercase().contains("free quota");
            (code == "Arrearage" || code == "AllocationQuota.FreeTierOnly" || free_quota)
                .then(|| ProviderError::QuotaExhausted(truncate(body, 400)))
        }
        _ => None,
    }
}

fn error_code(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let c = if v["error"].is_object() {
        &v["error"]["code"]
    } else {
        &v["code"]
    };
    c.as_str().map(str::to_string)
}

/// No list-models endpoint is documented; models are entered manually (doc:
/// "Model discovery", tracker GW-13).
pub fn parse_models(_json: &Value) -> Option<Result<Vec<crate::types::ModelInfo>, ProviderError>> {
    None
}

/// Request shaping (doc: "OpenAI compatibility"):
/// - "Qwen series models do not currently support `required`" for
///   `tool_choice`: drop it, which leaves the default (`auto`).
/// - "Do not pass `stream_options` in non-streaming requests".
pub fn adjust_request(model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    if model.to_ascii_lowercase().starts_with("qwen")
        && obj.get("tool_choice").and_then(Value::as_str) == Some("required")
    {
        obj.remove("tool_choice");
    }
    if obj.get("stream").and_then(Value::as_bool) != Some(true) {
        obj.remove("stream_options");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn openai_err(code: &str, message: &str) -> String {
        json!({"error": {"code": code, "message": message, "type": code}}).to_string()
    }

    #[test]
    fn per_minute_quota_wording_is_rate_limit() {
        // Codes and messages as listed in the doc's error table; the TPM rows
        // document only a message, so those bodies carry no code.
        let msg_only = |m: &str| json!({"error": {"message": m}}).to_string();
        for body in [
            openai_err("Throttling.RateQuota", "Requests rate limit exceeded"),
            msg_only("Allocated quota exceeded"),
            msg_only("You exceeded your current quota"),
            msg_only("Request rate increased too quickly"),
            openai_err(
                "Throttling.ResourceExhausted",
                "Throttling.ResourceExhausted",
            ),
        ] {
            let d = Some(Duration::from_secs(60));
            assert_eq!(
                classify(429, &body, d),
                Some(ProviderError::RateLimited { retry_after: d })
            );
        }
    }

    #[test]
    fn billing_403_is_quota() {
        let arrears = json!({"code": "Arrearage", "message": "Access denied, please make sure your account is in good standing.", "request_id": "r1"});
        assert!(matches!(
            classify(403, &arrears.to_string(), None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert!(matches!(
            classify(
                403,
                &openai_err("AllocationQuota.FreeTierOnly", "free tier only"),
                None
            ),
            Some(ProviderError::QuotaExhausted(_))
        ));
        let free = openai_err("AccessDenied", "The free quota of the model is exhausted");
        assert!(matches!(
            classify(403, &free, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(classify(403, &openai_err("AccessDenied", "no"), None), None);
    }

    #[test]
    fn other_statuses_fall_back() {
        let ctx = openai_err(
            "context_length_exceeded",
            "Range of input length should be [1, 98304]",
        );
        assert_eq!(classify(400, &ctx, None), None);
        assert!(matches!(
            ProviderError::from_http(400, &ctx, None),
            ProviderError::ContextTooLong(_)
        ));
        assert_eq!(
            classify(401, &openai_err("invalid_api_key", "bad"), None),
            None
        );
    }

    #[test]
    fn qwen_required_tool_choice_dropped() {
        let mut body = json!({"model": "qwen-plus", "tool_choice": "required", "tools": []});
        adjust_request("qwen-plus", &mut body);
        assert!(body.get("tool_choice").is_none());
        let mut other = json!({"tool_choice": "required"});
        adjust_request("deepseek-v3", &mut other);
        assert_eq!(other["tool_choice"], "required");
        let mut auto = json!({"tool_choice": "auto"});
        adjust_request("qwen-max", &mut auto);
        assert_eq!(auto["tool_choice"], "auto");
    }

    #[test]
    fn stream_options_only_when_streaming() {
        let mut body = json!({"stream_options": {"include_usage": true}});
        adjust_request("qwen-plus", &mut body);
        assert!(body.get("stream_options").is_none());
        let mut s = json!({"stream": true, "stream_options": {"include_usage": true}});
        adjust_request("qwen-plus", &mut s);
        assert!(s.get("stream_options").is_some());
    }
}
