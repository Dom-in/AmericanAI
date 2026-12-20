use super::*;

fn decide(content: &str) -> StoreDecision {
    should_store(Candidate { title: "", content })
}

#[test]
fn rejects_empty_trivial_and_chatty_content() {
    assert_eq!(decide("   \n"), StoreDecision::Reject(RejectReason::Empty));
    assert_eq!(decide("ok"), StoreDecision::Reject(RejectReason::Chatty));
    assert_eq!(
        decide("Thanks, sounds good!"),
        StoreDecision::Reject(RejectReason::Chatty)
    );
    assert_eq!(
        decide("Got it, will do."),
        StoreDecision::Reject(RejectReason::Chatty)
    );
    assert_eq!(
        decide("rustfmt"),
        StoreDecision::Reject(RejectReason::Trivial)
    );
    assert_eq!(
        decide("-----=====-----"),
        StoreDecision::Reject(RejectReason::NoInformation)
    );
    assert_eq!(
        decide("a b ---------------------------------"),
        StoreDecision::Reject(RejectReason::NoInformation)
    );
}

#[test]
fn accepts_real_knowledge() {
    assert!(decide("Always use tabs.").is_store());
    assert!(
        decide("The billing service retries failed webhooks three times with backoff.").is_store()
    );
    assert!(
        decide("Commit 9fceb02d0ae598e95dc970b74767f19372d61af8 introduced the regression.")
            .is_store()
    );
    assert!(decide("The access token is refreshed hourly by the gateway.").is_store());
    assert!(decide("Set password: <your-password> in the config before starting.").is_store());
    assert!(
        decide(
            "scikit-learn (import as sk-learn-is-not-a-real-module-name) is used for clustering."
        )
        .is_store()
    );
    assert!(
        decide("Task-tracking uses the task-1234567890123456789012345 identifier format.")
            .is_store()
    );
    assert!(decide("Docs live at https://docs.example.com/guide?x=1 and are public.").is_store());
}

#[test]
fn rejects_oversized_content() {
    let big = "word ".repeat(5000);
    assert!(matches!(
        decide(&big),
        StoreDecision::Reject(RejectReason::TooLarge { .. })
    ));
}

#[test]
fn detects_credentials() {
    let cases: &[(&str, &str)] = &[
        (
            "key is sk-ant-api03-AbCdEf0123456789AbCdEf0123456789",
            "anthropic api key",
        ),
        (
            "OPENAI: sk-proj-abcdEFGH1234ijklMNOP5678qrst",
            "openai api key",
        ),
        ("use sk-abcdEFGH1234ijklMNOP5678qrstUVWX", "api key"),
        (
            "token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "github token",
        ),
        (
            "slack xoxb-123456789012-123456789012-abcdefghijklmnopqrstuvwx",
            "slack token",
        ),
        ("aws AKIAIOSFODNN7EXAMPLE is the id", "aws access key id"),
        (
            "google AIzaSyA1234567890abcdefghijklmnopqrstuvw",
            "google api key",
        ),
        (
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEow...\n-----END RSA PRIVATE KEY-----",
            "private key",
        ),
        ("-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl", "private key"),
        (
            "send Authorization: Bearer abcdef0123456789abcdef0123456789",
            "authorization header value",
        ),
        (
            "jwt eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
            "json web token",
        ),
        (
            "db at postgres://admin:hunter2@db.internal:5432/app",
            "credentials in url",
        ),
        (
            "the admin password: hunter2abc for staging",
            "secret assignment",
        ),
        ("API_KEY=\"9f8e7d6c5b4a3f2e1d0c\"", "secret assignment"),
        ("client_secret = Zx81kkP0qLm27", "secret assignment"),
    ];
    for (text, expected) in cases {
        assert_eq!(find_secret(text), Some(*expected), "{text}");
        assert!(
            matches!(
                decide(text),
                StoreDecision::Reject(RejectReason::ContainsSecret(_))
            ),
            "{text}"
        );
    }
}

#[test]
fn secret_in_title_is_rejected_and_never_echoed() {
    let d = should_store(Candidate {
        title: "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        content: "The deploy token for the CI pipeline lives in the vault.",
    });
    let StoreDecision::Reject(reason) = d else {
        panic!("expected rejection")
    };
    assert!(!reason.to_string().contains("ghp_"));
}

#[test]
fn formats_only_the_shared_scanner_knows_are_refused_too() {
    for (text, kind) in [
        (
            "the bot uses 123456789:AAabcdefghijklmnopqrstuvwxyz0123456",
            "telegram_bot_token",
        ),
        (
            "hooks are signed with whsec_AbCdEf0123456789AbCd",
            "stripe_webhook_secret",
        ),
        (
            "search uses pplx-0123456789abcdef0123456789abcdef",
            "perplexity_api_key",
        ),
    ] {
        assert_eq!(find_secret(text), Some(kind), "{text}");
        assert!(!decide(text).is_store());
    }
}

#[test]
fn probable_secrets_are_hidden_and_knowledge_is_kept() {
    assert_eq!(
        redact_probable("Staging login: admin, password: correcthorse, port 8443."),
        "Staging login: admin, password: [redacted], port 8443."
    );
    for kept in [
        "The gateway uses basic authentication and bearer authorization.",
        "Set password: <your-password> in the config before starting.",
        "Set API_KEY=${OPENAI_API_KEY} before starting.",
        "max_tokens: 4096 is enough for summaries.",
        "Commit 9fceb02d0ae598e95dc970b74767f19372d61af8 introduced the regression.",
        "The access token is refreshed hourly by the gateway.",
    ] {
        assert_eq!(redact_probable(kept), kept);
        assert!(decide(kept).is_store(), "{kept}");
    }
}

#[test]
fn tags_are_checked_before_they_are_lower_cased() {
    assert!(find_secret_in_tags(&["rust".into(), "AKIAIOSFODNN7EXAMPLE".into()]).is_some());
    assert!(find_secret_in_tags(&["password: correcthorse".into()]).is_some());
    assert!(find_secret_in_tags(&["rust".into(), "failure:timeout".into()]).is_none());
}
