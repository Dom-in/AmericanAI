//! Unit tests of the REST client helpers.

use super::*;
use reqwest::header::HeaderName;

#[test]
fn rate_limits_and_statuses() {
    let now = Utc.timestamp_opt(1_000, 0).unwrap();
    let mut h = HeaderMap::new();
    h.insert(
        HeaderName::from_static("x-ratelimit-remaining"),
        HeaderValue::from_static("0"),
    );
    h.insert(
        HeaderName::from_static("x-ratelimit-reset"),
        HeaderValue::from_static("4600"),
    );
    assert!(matches!(
        classify(403, &h, r#"{"message":"API rate limit exceeded"}"#, now),
        CiError::RateLimited { reset_at: Some(t) } if t.timestamp() == 4600
    ));
    assert!(matches!(
        classify(401, &HeaderMap::new(), r#"{"message":"Bad credentials"}"#, now),
        CiError::Auth(m) if m == "Bad credentials"
    ));
    assert!(matches!(
        classify(410, &HeaderMap::new(), "gone", now),
        CiError::NotFound(_)
    ));
    assert_eq!(enc("a b/c"), "a%20b%2Fc");
}

#[test]
fn rejects_bad_configuration_without_echoing_the_token() {
    assert!(RestGitHub::new("ftp://x", "t").is_err());
    // Cleartext only to loopback.
    assert!(RestGitHub::new("http://api.github.example", "t").is_err());
    assert!(RestGitHub::new("http://10.0.0.5:8080", "t").is_err());
    assert!(RestGitHub::new("http://127.0.0.1:8080", "t").is_ok());
    assert!(RestGitHub::new("http://localhost:1", "t").is_ok());
    assert!(RestGitHub::new("http://[::1]:1", "t").is_ok());
    assert!(RestGitHub::new("https://api.github.com", "t").is_ok());
    let local = RestGitHub::new("http://127.0.0.1:1", "t").unwrap();
    assert!(local.check_redirect("http://127.0.0.1:2/blob").is_ok());
    assert!(local.check_redirect("http://evil.test/blob").is_err());
    let remote = RestGitHub::new("https://api.github.com", "t").unwrap();
    assert!(remote.check_redirect("http://127.0.0.1/blob").is_err());
    assert!(matches!(
        RestGitHub::new("https://x", " "),
        Err(CiError::MissingCredential(_))
    ));
    let e = RestGitHub::new("https://x", "secret\nvalue").err().unwrap();
    assert!(!e.to_string().contains("secret"));
}
