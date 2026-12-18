//! Error classification, key handling and signing.

use crate::server::*;
use aai_gateway::providers::BedrockCredentials;
use aai_gateway::*;
use serde_json::json;

#[tokio::test]
async fn aws_errors_map_to_the_right_failure_class() {
    let (p, s) = stand_in().await;
    let cases: &[(u16, &str, &str, &str)] = &[
        (
            429,
            "ThrottlingException",
            "Too many requests",
            "rate_limited",
        ),
        (
            429,
            "ModelNotReadyException",
            "Model is loading",
            "rate_limited",
        ),
        (
            400,
            "ServiceQuotaExceededException",
            "exceeds the service quota",
            "quota_exhausted",
        ),
        (
            403,
            "AccessDeniedException",
            "You don't have access to the model",
            "auth",
        ),
        (
            404,
            "ResourceNotFoundException",
            "Could not resolve the foundation model",
            "model_not_found",
        ),
        (
            400,
            "ValidationException",
            "Input is too long for requested model.",
            "context_too_long",
        ),
        (
            400,
            "ValidationException",
            "Malformed input request",
            "invalid_request",
        ),
        (
            503,
            "ServiceUnavailableException",
            "Too many connections",
            "server",
        ),
        (408, "ModelTimeoutException", "timed out", "timeout"),
        (
            404,
            "ResourceNotFoundException",
            "Model use case details have not been submitted for this account.",
            "auth",
        ),
    ];
    for (status, t, msg, kind) in cases {
        *s.fail.lock().unwrap() =
            Some((*status, t.to_string(), json!({"message": msg}).to_string()));
        let e = p.chat(&ask("m")).await.unwrap_err();
        assert_eq!(e.kind(), *kind, "{t} {msg}: {e:?}");
        if *t == "ThrottlingException" {
            assert_eq!(e.retry_after(), Some(std::time::Duration::from_secs(7)));
        }
        if msg.contains("use case") {
            assert_eq!(e.class(), FailureClass::AccountUnavailable);
            assert!(e.to_string().contains("use-case form"), "{e}");
        }
    }
    // The same mapping applies before a stream starts.
    *s.fail.lock().unwrap() = Some((429, "ThrottlingException".into(), "{}".into()));
    assert_eq!(
        p.chat_stream(&ask("m")).await.err().unwrap().kind(),
        "rate_limited"
    );
}

#[tokio::test]
async fn wrong_key_is_an_auth_failure_and_never_echoed() {
    let (p, s) = stand_in_with(BedrockCredentials::ApiKey("ABSKwrongKeyValue000".into())).await;
    let e = p.list_models().await.unwrap_err();
    assert_eq!(e.class(), FailureClass::AccountUnavailable);
    assert!(!e.to_string().contains("ABSKwrongKeyValue000"));

    // A server that echoes the key back in its message gets it redacted.
    let (p, s2) = stand_in().await;
    *s2.fail.lock().unwrap() = Some((
        403,
        "AccessDeniedException".into(),
        json!({"message": format!("key {KEY} denied")}).to_string(),
    ));
    let e = p.chat(&ask("m")).await.unwrap_err();
    assert!(
        !e.to_string().contains(KEY) && e.to_string().contains("[redacted]"),
        "{e}"
    );
    drop(s);
}

#[tokio::test]
async fn sigv4_signs_and_empty_key_fails_without_any_request() {
    // A SigV4 account sends a signed request. The stand-in only accepts the
    // test API key, so the signed request is refused as an auth failure.
    let (p, s) = stand_in_with(BedrockCredentials::SigV4 {
        access_key_id: "AKIDEXAMPLE".into(),
        secret_access_key: "secret".into(),
        session_token: None,
    })
    .await;
    assert_eq!(p.chat(&ask("m")).await.unwrap_err().kind(), "auth");
    let auth = s.auth.lock().unwrap().clone();
    assert_eq!(auth.len(), 1);
    assert!(
        auth[0].starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{}",
        auth[0]
    );
    assert!(!auth[0].contains("secret"));
    let date = s.amz_date.lock().unwrap().clone();
    assert_eq!(date.len(), 1);
    assert_eq!(date[0].len(), 16, "x-amz-date like 20261218T120000Z");
    assert!(date[0].ends_with('Z'));

    let (p2, s2) = stand_in_with(BedrockCredentials::ApiKey("  ".into())).await;
    assert_eq!(
        p2.list_models().await.unwrap_err().kind(),
        "missing_credential"
    );
    assert!(s2.auth.lock().unwrap().is_empty());
}
