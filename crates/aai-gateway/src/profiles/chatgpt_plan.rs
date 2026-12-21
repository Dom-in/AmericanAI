//! ChatGPT plan profile. Facts from
//! <https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery>
//! and `.../models-and-inference` (read 2026-12-20).
//!
//! Messages keep OpenAI's code so the screens can say exactly what OpenAI
//! answered. No reset time is ever added: OpenAI says not to infer one.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::{ProviderError, truncate};
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// Usage counts against the user's plan; OpenAI lists no price per token.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

pub const NOT_ELIGIBLE: &str = "subscription_sharing_user_not_eligible";
/// Start of the message when OpenAI refuses the plan for another reason: the
/// country, a workspace rule or this app. Signing in again changes nothing.
pub const REFUSED_HERE: &str = "OpenAI does not allow the ChatGPT plan here";
pub const LIMIT_REACHED: &str = "subscription_sharing_usage_limit_exceeded";

/// The error for one of OpenAI's documented codes.
pub fn by_code(code: &str, param: Option<&str>) -> Option<ProviderError> {
    Some(match code {
        NOT_ELIGIBLE => ProviderError::Auth(format!(
            "OpenAI says this ChatGPT account, workspace or plan cannot be used in other apps ({code})"
        )),
        LIMIT_REACHED => ProviderError::QuotaExhausted(format!(
            "OpenAI says a usage limit was reached. It can be the limit of your ChatGPT plan or the limit set for this app; see ChatGPT settings, Usage ({code})"
        )),
        "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" => {
            ProviderError::Server {
                status: 503,
                message: format!("OpenAI could not check your ChatGPT plan right now ({code})"),
            }
        }
        "subscription_sharing_unsupported_capability" => ProviderError::Unsupported(format!(
            "the ChatGPT plan does not accept {} ({code})",
            param.unwrap_or("part of this request")
        )),
        "subscription_sharing_route_not_supported" => ProviderError::InvalidRequest(format!(
            "this kind of request is not available with a ChatGPT plan ({code})"
        )),
        "subscription_sharing_invalid_user" => ProviderError::Auth(format!(
            "OpenAI did not accept the ChatGPT sign-in; try signing in again ({code})"
        )),
        "chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context" => {
            ProviderError::Auth(format!("{REFUSED_HERE}: this app may not use it ({code})"))
        }
        _ => return None,
    })
}

pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let err = &v["error"];
    if let Some(e) = err["code"]
        .as_str()
        .and_then(|c| by_code(c, err["param"].as_str()))
    {
        return Some(e);
    }
    // Refusals before a request starts carry `{"detail": "..."}`.
    let detail = truncate(v["detail"].as_str()?, 300);
    Some(match status {
        401 => ProviderError::Auth(format!(
            "OpenAI did not accept the ChatGPT sign-in: {detail}"
        )),
        403 => ProviderError::Auth(format!("{REFUSED_HERE}: {detail}")),
        _ => return None,
    })
}

/// `{"models": [{"slug", "display_name", "visibility"}]}`, in OpenAI's order.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let Some(models) = json["models"].as_array() else {
        return Some(Err(ProviderError::Decode(
            "the ChatGPT model list could not be read".into(),
        )));
    };
    Some(Ok(models
        .iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["slug"].as_str().filter(|s| !s.is_empty())?);
            if let Some(name) = m["display_name"].as_str().filter(|n| !n.is_empty()) {
                info.display_name = name.to_string();
            }
            Some(info)
        })
        .collect()))
}

/// The adapter already sends only the documented fields.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    fn err(status: u16, code: &str) -> ProviderError {
        let body = json!({"error": {"code": code, "message": "m", "param": "tools"}}).to_string();
        classify(status, &body, Some(Duration::from_secs(9))).unwrap()
    }

    #[test]
    fn documented_codes() {
        let e = err(429, LIMIT_REACHED);
        assert!(matches!(&e, ProviderError::QuotaExhausted(m) if m.contains(LIMIT_REACHED)));
        assert_eq!(e.retry_after(), None, "no reset time is made up");
        assert_eq!(
            err(403, NOT_ELIGIBLE).class(),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            err(503, "subscription_sharing_usage_unavailable").class(),
            FailureClass::Transient
        );
        assert!(
            err(400, "subscription_sharing_unsupported_capability")
                .to_string()
                .contains("tools")
        );
    }

    #[test]
    fn refusals_before_the_request_starts() {
        let e = classify(403, r#"{"detail":"region not supported"}"#, None).unwrap();
        assert!(e.to_string().contains("region not supported"));
        assert_eq!(classify(500, r#"{"detail":"x"}"#, None), None);
        assert_eq!(classify(502, "<html>", None), None);
    }

    #[test]
    fn only_listed_models_in_openais_order() {
        let list = parse_models(&json!({"models": [
            {"slug": "b", "display_name": "B", "visibility": "list"},
            {"slug": "hidden", "display_name": "H", "visibility": "hide"},
            {"slug": "a", "visibility": "list"},
        ]}))
        .unwrap()
        .unwrap();
        let names: Vec<_> = list
            .iter()
            .map(|m| (m.model_id.as_str(), m.display_name.as_str()))
            .collect();
        assert_eq!(names, vec![("b", "B"), ("a", "a")]);
        assert!(list.iter().all(|m| m.pricing.is_none()));
        assert!(parse_models(&json!({"data": []})).unwrap().is_err());
    }
}
