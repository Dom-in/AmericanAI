//! Generic HTTP error rules: the fallback when a provider's profile has
//! nothing specific to say. Only unambiguous signals live here; anything a
//! provider words differently belongs in its profile.

use super::{ProviderError, truncate};
use std::time::Duration;

/// Wording that means the prompt does not fit the model's context window.
/// Sources: docs/integrations/providers/{llama-cpp,moonshot-kimi,zai-zhipu,baidu-qianfan}.md
/// (GW-11, GW-17).
const CONTEXT_PHRASES: &[&str] = &[
    "context length",
    "context_length",
    "context size", // llama.cpp: "exceeds the available context size"
    "context window",
    "too many tokens",
    "prompt is too long",    // Anthropic
    "prompt too long",       // Z.ai 1261
    "tokens too long",       // Qianfan "Prompt tokens too long", tokens_too_long
    "token length too long", // Kimi "Input token length too long"
    "maximum context",
];

/// Codes and phrases that mean "no credit or spend left" whatever the status.
/// A bare "quota", "credit" or "billing" is not here: per-minute limits at
/// Alibaba, Gemini and Azure say "quota" too (GW-8, GW-24, GW-36).
const EXHAUSTED_PHRASES: &[&str] = &[
    "insufficient_quota",           // OpenAI code (SambaNova's differs: its profile)
    "billing_hard_limit_reached",   // OpenAI
    "enforced_spend_limit_reached", // Anthropic tier cap (GW-23)
    "credit balance",               // Anthropic "credit balance is too low"
    "reached your specified api usage limits", // Anthropic owner limit (GW-23)
    "reached your specified workspace api usage limits",
    "budget_exceeded", // LiteLLM (GW-3)
];

impl ProviderError {
    /// Classify an HTTP error response with the generic rules only. Use
    /// [`super::classify`] to include the provider's profile.
    pub fn from_http(status: u16, body: &str, retry_after: Option<Duration>) -> Self {
        let lower = body.to_ascii_lowercase();
        let msg = truncate(body, 400);
        let mentions = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
        match status {
            401 | 403 => Self::Auth(msg),
            402 => Self::QuotaExhausted(msg),
            404 => Self::ModelNotFound(msg),
            408 => Self::Timeout,
            // 410 Gone: the model was retired (GW-39).
            410 => Self::ModelNotFound(msg),
            413 => Self::ContextTooLong(msg),
            429 if mentions(EXHAUSTED_PHRASES) => Self::QuotaExhausted(msg),
            429 => Self::RateLimited { retry_after },
            400 | 422 if mentions(CONTEXT_PHRASES) => Self::ContextTooLong(msg),
            400 | 422 if mentions(EXHAUSTED_PHRASES) => Self::QuotaExhausted(msg),
            400..=499 => Self::InvalidRequest(msg),
            529 => Self::RateLimited { retry_after }, // Anthropic "overloaded"
            // 503 with Retry-After: the server says when to come back (GW-19).
            503 if retry_after.is_some() => Self::RateLimited { retry_after },
            _ => Self::Server {
                status,
                message: msg,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::FailureClass;
    use super::*;

    fn class(status: u16, body: &str) -> FailureClass {
        ProviderError::from_http(status, body, None).class()
    }

    #[test]
    fn classifies_http_errors() {
        assert_eq!(class(429, "slow down"), FailureClass::Transient);
        assert_eq!(
            class(429, r#"{"error":{"code":"insufficient_quota"}}"#),
            FailureClass::AccountUnavailable
        );
        assert_eq!(class(401, "bad key"), FailureClass::AccountUnavailable);
        assert_eq!(
            class(400, "This model's maximum context length is 8192 tokens"),
            FailureClass::ModelIncompatible
        );
        assert_eq!(class(400, "bad field"), FailureClass::Fatal);
        assert_eq!(class(503, ""), FailureClass::Transient);
    }

    /// GW-8/24/36: a 429 that only says "quota" is a rate limit.
    #[test]
    fn a_429_mentioning_quota_is_a_rate_limit() {
        for body in [
            "You exceeded your current quota for requests per minute",
            r#"{"error":{"status":"RESOURCE_EXHAUSTED","message":"Quota exceeded for metric"}}"#,
            "credit check failed, try again",
        ] {
            assert!(
                matches!(
                    ProviderError::from_http(429, body, None),
                    ProviderError::RateLimited { .. }
                ),
                "{body}"
            );
        }
        // Unambiguous codes still mean exhausted.
        for body in [
            r#"{"error":{"details":{"error_code":"enforced_spend_limit_reached"}}}"#,
            "billing_hard_limit_reached",
        ] {
            assert_eq!(class(429, body), FailureClass::AccountUnavailable, "{body}");
        }
        assert_eq!(
            class(400, "You have reached your specified API usage limits"),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            class(422, r#"{"error":{"type":"budget_exceeded"}}"#),
            FailureClass::AccountUnavailable
        );
    }

    /// GW-39: 410 Gone means the model was retired.
    #[test]
    fn gone_is_model_incompatible() {
        assert_eq!(
            class(410, "model_deprecated"),
            FailureClass::ModelIncompatible
        );
    }

    /// GW-19: Retry-After on 503 is kept.
    #[test]
    fn retry_after_on_503_is_kept() {
        let e = ProviderError::from_http(503, "busy", Some(Duration::from_secs(12)));
        assert_eq!(e.retry_after(), Some(Duration::from_secs(12)));
        assert_eq!(e.class(), FailureClass::Transient);
    }

    /// GW-11/17: providers' context wording.
    #[test]
    fn more_context_length_phrases() {
        for body in [
            "request (9000 tokens) exceeds the available context size (8192)",
            "Input token length too long",
            r#"{"error":{"code":"1261","message":"Prompt too long"}}"#,
            "Prompt tokens too long",
        ] {
            assert_eq!(class(400, body), FailureClass::ModelIncompatible, "{body}");
        }
    }

    #[test]
    fn local_server_down_is_account_unavailable() {
        let e = ProviderError::local_server_down("connection refused");
        assert!(e.is_local_server_down());
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
        assert_eq!(
            ProviderError::Network("reset".into()).class(),
            FailureClass::Transient
        );
    }

    #[test]
    fn body_errors_use_their_code() {
        use serde_json::json;
        let e = super::super::classify_body_error(None, &json!({"code": 429, "message": "slow"}));
        assert!(matches!(e, ProviderError::RateLimited { .. }));
        let e = super::super::classify_body_error(None, &json!({"code": "402", "message": "x"}));
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
        let e = super::super::classify_body_error(None, &json!({"message": "boom"}));
        assert!(matches!(e, ProviderError::Server { status: 500, .. }));
        assert!(
            super::super::base_resp_error(None, &json!({"base_resp": {"status_code": 0}}))
                .is_none()
        );
        assert!(
            super::super::base_resp_error(
                None,
                &json!({"base_resp": {"status_code": 1008, "status_msg": "insufficient balance"}})
            )
            .is_some()
        );
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        let s = "ééééé";
        assert!(truncate(s, 3).starts_with('é'));
    }
}
