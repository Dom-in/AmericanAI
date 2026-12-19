//! Bedrock error classification.
//!
//! `ProviderError::from_http` keys mainly on the HTTP status, which is not
//! enough for Bedrock (for example a 400 may be a quota or a context error, and
//! the Anthropic use-case form arrives as a 404). AWS names the error type in
//! the `x-amzn-ErrorType` header (`ThrottlingException:http://...`) and/or a
//! `__type` body field (`com.amazon.coral...#ThrottlingException`); in-stream
//! failures carry it as the `:exception-type` header. See
//! docs/integrations/providers/amazon-bedrock.md, "Rate limits and usage info".

use crate::error::{ProviderError, truncate};
use serde_json::Value;
use std::time::Duration;

/// Shown when the Anthropic first-time-use (use-case) form was never submitted.
pub(crate) const FTU_HELP: &str = "this AWS account has not submitted the Anthropic use-case form, which Amazon Bedrock requires before any Anthropic model can be used. The account owner should open the Amazon Bedrock console in this Region, go to Model catalog (or Model access), choose an Anthropic model, submit the use-case details, wait a few minutes, then retry";

/// Send a request; on a non-success status, classify the AWS error.
/// `secret` is removed from any text that ends up in the error.
pub(crate) async fn send(
    rb: reqwest::RequestBuilder,
    secret: &str,
) -> Result<reqwest::Response, ProviderError> {
    let resp = rb.send().await.map_err(|e| redact_err(e.into(), secret))?;
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let headers = resp.headers();
    let retry_after = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|s| Duration::from_secs_f64(s.max(0.0)));
    let header_type = headers
        .get("x-amzn-errortype")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.unwrap_or_default();
    Err(from_response(
        status,
        header_type.as_deref(),
        &body,
        retry_after,
        secret,
    ))
}

pub(crate) fn from_response(
    status: u16,
    header_type: Option<&str>,
    body: &str,
    retry_after: Option<Duration>,
    secret: &str,
) -> ProviderError {
    let json: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error_type = header_type
        .map(normalise_type)
        .filter(|t| !t.is_empty())
        .or_else(|| json["__type"].as_str().map(normalise_type))
        .or_else(|| json["code"].as_str().map(normalise_type))
        .unwrap_or_default();
    let message = json["message"]
        .as_str()
        .or_else(|| json["Message"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.to_string());
    let message = redact(&truncate(&message, 400), secret);
    classify(&error_type, status, &message, retry_after)
}

/// `ThrottlingException:http://internal...` → `ThrottlingException`;
/// `com.amazon.coral.service#ThrottlingException` → `ThrottlingException`.
fn normalise_type(raw: &str) -> String {
    let t = raw.split(':').next().unwrap_or(raw);
    t.rsplit('#').next().unwrap_or(t).trim().to_string()
}

/// Map an AWS error type name (any case, header or `:exception-type` form) to a
/// classified error. `status` is 0 when unknown (in-stream exceptions).
pub(crate) fn classify(
    error_type: &str,
    status: u16,
    message: &str,
    retry_after: Option<Duration>,
) -> ProviderError {
    let t = error_type.to_ascii_lowercase();
    let lower = message.to_ascii_lowercase();
    let msg = || {
        if error_type.is_empty() {
            message.to_string()
        } else {
            format!("{error_type}: {message}")
        }
    };
    // The use-case form error is reported as `FTUFormNotFilled` or as a
    // ResourceNotFoundException whose message mentions the use-case details.
    if t.contains("ftuformnotfilled")
        || lower.contains("use case details")
        || lower.contains("use-case details")
    {
        return ProviderError::Auth(format!("{FTU_HELP}. AWS said: {message}"));
    }
    match t.as_str() {
        "throttlingexception" | "toomanyrequestsexception" | "modelnotreadyexception" => {
            ProviderError::RateLimited { retry_after }
        }
        "servicequotaexceededexception" => ProviderError::QuotaExhausted(msg()),
        "accessdeniedexception"
        | "unrecognizedclientexception"
        | "invalidclienttokenid"
        | "incompletesignature"
        | "incompletesignatureexception"
        | "notauthorized"
        | "requestexpired"
        | "expiredtokenexception"
        | "invalidsignatureexception"
        | "signaturedoesnotmatch"
        | "missingauthenticationtokenexception" => ProviderError::Auth(msg()),
        "resourcenotfoundexception" => ProviderError::ModelNotFound(msg()),
        "validationexception" if mentions_context(&lower) => ProviderError::ContextTooLong(msg()),
        "validationexception" => ProviderError::InvalidRequest(msg()),
        "modeltimeoutexception" => ProviderError::Timeout,
        "internalserverexception"
        | "serviceunavailableexception"
        | "modelerrorexception"
        | "modelstreamerrorexception" => ProviderError::Server {
            status: if status == 0 {
                default_status(&t)
            } else {
                status
            },
            message: msg(),
        },
        "unknownoperationexception" => ProviderError::Unsupported(msg()),
        _ if status == 0 => ProviderError::Server {
            status: 500,
            message: msg(),
        },
        _ => ProviderError::from_http(status, &msg(), retry_after),
    }
}

fn default_status(t: &str) -> u16 {
    match t {
        "serviceunavailableexception" => 503,
        "modelerrorexception" | "modelstreamerrorexception" => 424,
        _ => 500,
    }
}

fn mentions_context(lower: &str) -> bool {
    [
        "context length",
        "context window",
        "context_window",
        "too many tokens",
        "too many input tokens",
        "input is too long",
        "prompt is too long",
        "maximum context",
        "too long",
    ]
    .iter()
    .any(|n| lower.contains(n))
}

/// Replace every occurrence of `secret` with a marker. Short or empty secrets
/// are skipped (they would match ordinary text and carry no risk).
pub(crate) fn redact(text: &str, secret: &str) -> String {
    if secret.len() < 8 {
        return text.to_string();
    }
    text.replace(secret, "[redacted]")
}

fn redact_err(e: ProviderError, secret: &str) -> ProviderError {
    match e {
        ProviderError::Network(m) => ProviderError::Network(redact(&m, secret)),
        ProviderError::Decode(m) => ProviderError::Decode(redact(&m, secret)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::FailureClass;

    fn body(t: &str, m: &str) -> String {
        serde_json::json!({"__type": t, "message": m}).to_string()
    }

    #[test]
    fn reads_the_type_from_header_or_body() {
        let e = from_response(
            400,
            Some(
                "ServiceQuotaExceededException:http://internal.amazon.com/coral/com.amazon.bedrock/",
            ),
            r#"{"message":"exceeds the service quota"}"#,
            None,
            "",
        );
        assert!(matches!(e, ProviderError::QuotaExhausted(_)), "{e:?}");
        let e = from_response(
            400,
            None,
            &body("com.amazon.coral.validate#ValidationException", "bad field"),
            None,
            "",
        );
        assert!(matches!(e, ProviderError::InvalidRequest(_)), "{e:?}");
    }

    #[test]
    fn maps_documented_error_types() {
        let cases: &[(&str, u16, &str, FailureClass, &str)] = &[
            (
                "ThrottlingException",
                429,
                "slow down",
                FailureClass::Transient,
                "rate_limited",
            ),
            (
                "ModelNotReadyException",
                429,
                "loading",
                FailureClass::Transient,
                "rate_limited",
            ),
            (
                "ServiceQuotaExceededException",
                400,
                "quota",
                FailureClass::AccountUnavailable,
                "quota_exhausted",
            ),
            (
                "AccessDeniedException",
                403,
                "no access",
                FailureClass::AccountUnavailable,
                "auth",
            ),
            (
                "UnrecognizedClientException",
                403,
                "bad token",
                FailureClass::AccountUnavailable,
                "auth",
            ),
            (
                "ResourceNotFoundException",
                404,
                "no such model",
                FailureClass::ModelIncompatible,
                "model_not_found",
            ),
            (
                "ValidationException",
                400,
                "Input is too long for requested model.",
                FailureClass::ModelIncompatible,
                "context_too_long",
            ),
            (
                "ValidationException",
                400,
                "temperature must be <= 1",
                FailureClass::Fatal,
                "invalid_request",
            ),
            (
                "ModelTimeoutException",
                408,
                "slow",
                FailureClass::Transient,
                "timeout",
            ),
            (
                "InternalServerException",
                500,
                "oops",
                FailureClass::Transient,
                "server",
            ),
            (
                "ServiceUnavailableException",
                503,
                "busy",
                FailureClass::Transient,
                "server",
            ),
            (
                "ModelErrorException",
                424,
                "model failed",
                FailureClass::Transient,
                "server",
            ),
            (
                "FTUFormNotFilled",
                404,
                "form",
                FailureClass::AccountUnavailable,
                "auth",
            ),
        ];
        for (t, status, m, class, kind) in cases {
            let e = from_response(*status, None, &body(t, m), None, "");
            assert_eq!(e.class(), *class, "{t}: {e:?}");
            assert_eq!(e.kind(), *kind, "{t}: {e:?}");
        }
    }

    #[test]
    fn use_case_form_message_tells_the_owner_what_to_do() {
        let e = from_response(
            404,
            Some("ResourceNotFoundException"),
            r#"{"message":"Model use case details have not been submitted for this account. Fill out the Anthropic use case details form before using the model."}"#,
            None,
            "",
        );
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
        let s = e.to_string();
        assert!(
            s.contains("use-case form") && s.contains("Model catalog"),
            "{s}"
        );
    }

    #[test]
    fn throttling_keeps_retry_after_and_stream_types_are_case_insensitive() {
        let e = from_response(
            429,
            Some("ThrottlingException"),
            "{}",
            Some(Duration::from_secs(3)),
            "",
        );
        assert_eq!(e.retry_after(), Some(Duration::from_secs(3)));
        let e = classify("throttlingException", 0, "Too many requests", None);
        assert_eq!(e.kind(), "rate_limited");
        let e = classify("modelStreamErrorException", 0, "boom", None);
        assert_eq!(
            e,
            ProviderError::Server {
                status: 424,
                message: "modelStreamErrorException: boom".into()
            }
        );
    }

    #[test]
    fn unknown_types_fall_back_to_status() {
        assert_eq!(from_response(401, None, "nope", None, "").kind(), "auth");
        assert_eq!(
            from_response(529, None, "", None, "").kind(),
            "rate_limited"
        );
        assert_eq!(classify("", 0, "?", None).kind(), "server");
    }

    #[test]
    fn secrets_are_redacted_from_messages() {
        let key = "ABSKexampleSecretKeyValue123";
        let e = from_response(
            403,
            Some("AccessDeniedException"),
            &body(
                "AccessDeniedException",
                &format!("token {key} is not valid"),
            ),
            None,
            key,
        );
        let s = e.to_string();
        assert!(!s.contains(key) && s.contains("[redacted]"), "{s}");
    }
}
