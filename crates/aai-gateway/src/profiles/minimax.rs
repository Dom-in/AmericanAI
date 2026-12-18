//! MiniMax profile (tracker GW-12).
//!
//! Source for every fact here: `docs/integrations/providers/minimax.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;

/// `GET /v1/models` returns "only `id`, `object`, `created`, `owned_by`; no
/// context window, pricing" (doc: "Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Errors are reported in `base_resp.status_code` / `status_msg`, and the
/// docs show them only with HTTP 200 (doc: "OpenAI compatibility"). A body
/// with a non-zero `base_resp.status_code` is classified by that code; any
/// other body uses the generic rules.
pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let v: Value = serde_json::from_str(body).ok()?;
    classify_base_resp(status, &v, retry_after)
}

/// Check `base_resp` on any response body or SSE chunk, including HTTP 200
/// ("checks `base_resp.status_code != 0` and converts it to a
/// `ProviderError`", doc: "Integration notes"). `None` when there is no
/// `base_resp`, the code is 0 (success) or the code is not documented.
///
/// Codes from the doc's "FailureClass mapping":
/// - 1004, 2049, 2057 (wrong key type) → Auth
/// - 1008, 2053, 2056, 2062, 2067 → QuotaExhausted
/// - 1002, 1039, 1041, 2045, 2046, 2047 → RateLimited
/// - 2022, 2069 (model missing / retired) → ModelNotFound; 2061, 2068 (plan
///   does not include model) → Unsupported
/// - 2013, 1026, 1027 → InvalidRequest
/// - 1000, 1001, 1024, 1033, 2064, 2066 → Server
pub fn classify_base_resp(
    http_status: u16,
    v: &Value,
    retry_after: Option<Duration>,
) -> Option<ProviderError> {
    let base = v.get("base_resp")?;
    let code = base["status_code"]
        .as_i64()
        .or_else(|| base["status_code"].as_str()?.parse().ok())?;
    let msg = || {
        let text = base["status_msg"].as_str().unwrap_or_default();
        truncate(&format!("MiniMax {code}: {text}"), 400)
    };
    Some(match code {
        1004 | 2049 | 2057 => ProviderError::Auth(msg()),
        1008 | 2053 | 2056 | 2062 | 2067 => ProviderError::QuotaExhausted(msg()),
        1002 | 1039 | 1041 | 2045..=2047 => ProviderError::RateLimited { retry_after },
        2022 | 2069 => ProviderError::ModelNotFound(msg()),
        2061 | 2068 => ProviderError::Unsupported(msg()),
        2013 | 1026 | 1027 => ProviderError::InvalidRequest(msg()),
        1000 | 1001 | 1024 | 1033 | 2064 | 2066 => ProviderError::Server {
            // The error may come with HTTP 200; report a server status then.
            status: if http_status >= 500 { http_status } else { 500 },
            message: msg(),
        },
        _ => return None,
    })
}

/// Ids only: the generic parser fits.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<crate::types::ModelInfo>, ProviderError>> {
    None
}

/// "`temperature` fixed at 1 and `top_p` fixed at 0.95 on MiniMax models"
/// (doc: "OpenAI compatibility"): both are removed so the fixed values apply.
/// All text models on the platform are MiniMax models.
pub fn adjust_request(_model: &str, body: &mut Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.remove("temperature");
        obj.remove("top_p");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `base_resp` shape from the chat reference: `status_code`, `status_msg`.
    fn resp(code: i64, msg: &str) -> Value {
        json!({"id": "", "choices": null, "base_resp": {"status_code": code, "status_msg": msg}})
    }

    #[test]
    fn success_and_missing_base_resp() {
        assert_eq!(classify_base_resp(200, &resp(0, "success"), None), None);
        assert_eq!(classify_base_resp(200, &json!({"choices": []}), None), None);
        assert_eq!(classify(500, "not json", None), None);
    }

    #[test]
    fn errors_inside_http_200() {
        assert!(matches!(
            classify_base_resp(200, &resp(1008, "insufficient balance"), None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert!(matches!(
            classify_base_resp(200, &resp(2049, "invalid api key"), None),
            Some(ProviderError::Auth(_))
        ));
        let d = Some(Duration::from_secs(3));
        assert_eq!(
            classify_base_resp(200, &resp(1002, "rate limit"), d),
            Some(ProviderError::RateLimited { retry_after: d })
        );
        assert!(matches!(
            classify_base_resp(200, &resp(2064, "high load"), None),
            Some(ProviderError::Server { status: 500, .. })
        ));
    }

    #[test]
    fn model_and_request_codes() {
        assert!(matches!(
            classify(200, &resp(2022, "model not found").to_string(), None),
            Some(ProviderError::ModelNotFound(_))
        ));
        assert!(matches!(
            classify(
                200,
                &resp(2061, "plan does not include model").to_string(),
                None
            ),
            Some(ProviderError::Unsupported(_))
        ));
        assert!(matches!(
            classify(400, &resp(2013, "invalid params").to_string(), None),
            Some(ProviderError::InvalidRequest(_))
        ));
        assert!(matches!(
            classify(200, &resp(2056, "usage limit exceeded").to_string(), None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        assert_eq!(classify(200, &resp(9999, "?").to_string(), None), None);
    }

    #[test]
    fn sampling_fields_removed() {
        let mut body =
            json!({"model": "MiniMax-M4", "temperature": 0.2, "top_p": 0.5, "messages": []});
        adjust_request("MiniMax-M4", &mut body);
        assert!(body.get("temperature").is_none() && body.get("top_p").is_none());
        assert!(body.get("messages").is_some());
    }
}
