//! Known credential formats, URLs, headers, PEM blocks and secret-named values.

use super::*;

#[test]
fn every_pattern_compiles() {
    assert_eq!(compiled_pattern_count(), PATTERNS.len() + 2);
    let mut kinds: Vec<&str> = PATTERNS.iter().map(|p| p.kind).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(kinds.len(), PATTERNS.len(), "pattern kinds are unique");
    assert!(
        PATTERNS.iter().all(|p| !p.source.is_empty()),
        "every pattern states its source"
    );
}

#[test]
fn known_credential_formats_are_found_and_removed() {
    let an = alnum();
    let url_safe = format!("{an}_-");
    let cases: Vec<(&str, String)> = vec![
        (
            "anthropic_api_key",
            format!("{}AA", sample("sk-ant-api03-", &url_safe, 93, 1)),
        ),
        (
            "anthropic_api_key",
            sample("sk-ant-admin01-", &url_safe, 95, 2),
        ),
        (
            "anthropic_api_key",
            sample("sk-ant-oat01-", &url_safe, 80, 3),
        ),
        ("openrouter_api_key", sample("sk-or-v1-", HEX, 64, 4)),
        ("openai_api_key", sample("sk-proj-", &url_safe, 120, 5)),
        ("openai_api_key", sample("sk-svcacct-", &url_safe, 120, 6)),
        (
            "openai_api_key_legacy",
            format!(
                "{}T3BlbkFJ{}",
                sample("sk-", &an, 20, 7),
                sample("", &an, 20, 8)
            ),
        ),
        ("sk_prefixed_key", sample("sk-", &an, 48, 9)),
        ("github_token", sample("ghp_", &an, 36, 10)),
        ("github_token", sample("gho_", &an, 36, 11)),
        ("github_token", sample("ghu_", &an, 36, 12)),
        ("github_token", sample("ghr_", &an, 76, 13)),
        ("github_app_installation_token", sample("ghs_", &an, 36, 14)),
        (
            "github_app_installation_token",
            format!(
                "ghs_123456_{}.{}.{}",
                sample("eyJ", &an, 40, 15),
                sample("eyJ", &an, 200, 16),
                sample("", &url_safe, 250, 17)
            ),
        ),
        (
            "github_fine_grained_pat",
            format!(
                "{}_{}",
                sample("github_pat_", &an, 22, 18),
                sample("", &an, 59, 19)
            ),
        ),
        ("gitlab_token", sample("glpat-", &an, 20, 20)),
        (
            "gitlab_token",
            format!(
                "{}.01{}",
                sample("glpat-", &url_safe, 40, 21),
                sample("", "0123456789abcdefghijklmnopqrstuvwxyz", 7, 22)
            ),
        ),
        (
            "aws_access_key_id",
            sample("AKIA", "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 16, 23),
        ),
        (
            "aws_access_key_id",
            sample("ASIA", "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 16, 24),
        ),
        ("stripe_key", sample("sk_live_", &an, 24, 25)),
        ("stripe_key", sample("rk_test_", &an, 99, 26)),
        ("stripe_key", sample("sk_org_live_", &an, 60, 27)),
        ("stripe_webhook_secret", sample("whsec_", &an, 32, 28)),
        (
            "slack_token",
            format!(
                "xoxb-{}-{}-{}",
                sample("", DIGITS, 12, 29),
                sample("", DIGITS, 12, 30),
                sample("", &an, 24, 31)
            ),
        ),
        (
            "slack_token",
            format!(
                "xoxp-{}-{}-{}-{}",
                sample("", DIGITS, 11, 32),
                sample("", DIGITS, 11, 33),
                sample("", DIGITS, 11, 34),
                sample("", HEX, 32, 35)
            ),
        ),
        ("slack_token", sample("xoxe.xoxp-1-", UPPER, 100, 36)),
        (
            "slack_app_token",
            format!(
                "xapp-1-{}-{}-{}",
                sample("A", UPPER, 10, 37),
                sample("", DIGITS, 13, 38),
                sample("", HEX, 64, 39)
            ),
        ),
        ("google_api_key", sample("AIza", &url_safe, 35, 40)),
        ("google_oauth_secret", sample("GOCSPX-", &url_safe, 28, 41)),
        (
            "huggingface_token",
            sample("hf_", &format!("{LOWER}{UPPER}"), 34, 42),
        ),
        ("groq_api_key", sample("gsk_", &an, 52, 43)),
        ("xai_api_key", sample("xai-", &an, 80, 44)),
        ("perplexity_api_key", sample("pplx-", &an, 48, 45)),
        ("replicate_api_token", sample("r8_", &an, 37, 46)),
        ("npm_token", sample("npm_", &an, 36, 47)),
        (
            "pypi_token",
            sample("pypi-AgEIcHlwaS5vcmc", &url_safe, 120, 48),
        ),
        (
            "sendgrid_api_key",
            format!("SG.{}.{}", sample("", &an, 22, 49), sample("", &an, 43, 50)),
        ),
        ("digitalocean_token", sample("dop_v1_", HEX, 64, 51)),
        ("twilio_api_key_sid", sample("SK", HEX, 32, 52)),
        (
            "telegram_bot_token",
            format!(
                "{}:A{}",
                sample("", "123456789", 10, 53),
                sample("", &an, 34, 54)
            ),
        ),
        (
            "discord_webhook_token",
            format!(
                "https://discord.com/api/webhooks/{}/{}",
                sample("", DIGITS, 18, 58),
                sample("", &url_safe, 68, 59)
            ),
        ),
        (
            "jwt",
            format!(
                "{}.{}.{}",
                sample("eyJ", &an, 33, 55),
                sample("eyJ", &an, 60, 56),
                sample("", &url_safe, 43, 57)
            ),
        ),
    ];
    for (kind, secret) in &cases {
        for text in [
            secret.clone(),
            format!("error: request with {secret} failed"),
            format!("key=\"{secret}\"\nnext line"),
            format!("({secret})"),
        ] {
            let findings = find_secrets(&text);
            // The named pattern, not a low-confidence piece next to it: since a
            // secret next to another finding is hidden too, the rest of a
            // webhook address can also be found as high entropy.
            let hit = findings.iter().find(|f| {
                f.confidence == Confidence::High
                    && (text[f.start..f.end].contains(secret.as_str())
                        || secret.contains(&text[f.start..f.end]))
            });
            let hit = hit.unwrap_or_else(|| panic!("{kind} not found in {text:?}"));
            assert_eq!(hit.kind, *kind, "{text:?}");
            assert_eq!(hit.confidence, Confidence::High);
            let cleaned = redact(&text);
            assert!(
                !cleaned.contains(secret.as_str()),
                "{kind} survived redaction: {cleaned}"
            );
            // No recognisable piece of it survives either.
            assert!(
                !cleaned.contains(&secret[secret.len() - 12..]),
                "{kind}: tail survived: {cleaned}"
            );
            assert!(cleaned.contains(REDACTED));
        }
    }
    let covered: std::collections::BTreeSet<&str> = cases.iter().map(|c| c.0).collect();
    for p in PATTERNS {
        assert!(
            covered.contains(p.kind)
                || ["private_key_pem", "authorization_value", "url_password"].contains(&p.kind),
            "pattern {} has no sample in this test",
            p.kind
        );
    }
}

#[test]
fn credentials_in_urls_headers_and_pem_blocks_are_removed() {
    let pw = "s3cr3t-p4ss";
    for (text, expect) in [
        (
            format!("postgres://app:{pw}@db.internal:5432/main"),
            "postgres://app:[redacted]@db.internal:5432/main".to_string(),
        ),
        (
            format!("clone https://oauth2:{pw}@git.example.com/x.git now"),
            "clone https://oauth2:[redacted]@git.example.com/x.git now".to_string(),
        ),
        (
            format!("redis://:{pw}@cache:6379"),
            "redis://:[redacted]@cache:6379".to_string(),
        ),
        (
            "Authorization: Bearer abcDEF123456ghiJKL".to_string(),
            "Authorization: Bearer [redacted]".to_string(),
        ),
        (
            "curl -H 'authorization: bearer abcDEF123456ghiJKL' https://x".to_string(),
            "curl -H 'authorization: bearer [redacted]' https://x".to_string(),
        ),
        (
            "sent header Basic dXNlcjpwYXNzd29yZA== to proxy".to_string(),
            "sent header Basic [redacted] to proxy".to_string(),
        ),
    ] {
        assert_eq!(redact(&text), expect);
    }
    // URLs without credentials are untouched, including ones with ports and @ in the path.
    for text in [
        "https://example.com:8443/a/b?c=d",
        "http://localhost:3000/users/@me",
        "mailto:someone@example.com",
        "see https://docs.rs/regex/1.0/regex/",
    ] {
        assert_eq!(redact(text), text);
    }
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7\nVJTUt9Us8cKjMzEfYyjiWA4R4/M2bS1GB4t7NXp98C3SC6dVMvDu\n";
    let pem = format!("-----BEGIN PRIVATE KEY-----\n{body}-----END PRIVATE KEY-----");
    let cleaned = redact(&format!("key file:\n{pem}\ntrailing text"));
    assert_eq!(cleaned, "key file:\n[redacted]\ntrailing text");
    for label in [
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
    ] {
        let pem = format!("-----BEGIN {label}-----\n{body}-----END {label}-----");
        assert_eq!(redact(&pem), REDACTED, "{label}");
    }
    // A block cut off before its end marker is removed to the end of the text.
    let cut = format!("-----BEGIN RSA PRIVATE KEY-----\n{body}");
    assert_eq!(redact(&format!("x {cut}")), "x [redacted]");
    // Public material is not a secret.
    let public = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQY=\n-----END PUBLIC KEY-----";
    assert_eq!(redact(public), public);
}

#[test]
fn values_named_like_secrets_are_removed_from_text() {
    for (text, expect) in [
        ("password=hunter2", "password=[redacted]"),
        ("PASSWORD: hunter2", "PASSWORD: [redacted]"),
        (
            "db_password = \"p w d\" # comment",
            "db_password = \"[redacted]\" # comment",
        ),
        (
            "{\"apiKey\": \"abc123\", \"user\": \"bob\"}",
            "{\"apiKey\": \"[redacted]\", \"user\": \"bob\"}",
        ),
        (
            "export OPENAI_API_KEY='abc123'",
            "export OPENAI_API_KEY='[redacted]'",
        ),
        (
            "GET /cb?code=1&access_token=abc123&state=xyz",
            "GET /cb?code=1&access_token=[redacted]&state=xyz",
        ),
        (
            "client_secret: abc123, client_id: my-app",
            "client_secret: [redacted], client_id: my-app",
        ),
        ("--token=abc123 --verbose", "--token=[redacted] --verbose"),
        ("pin: 0451", "pin: [redacted]"),
        ("passwd=0000", "passwd=[redacted]"),
        // A harmless name in front must not hide the sensitive one.
        (
            "login failed: password=abc123",
            "login failed: password=[redacted]",
        ),
        (
            "see https://host.test/cb?password=abc123&x=1",
            "see https://host.test/cb?password=[redacted]&x=1",
        ),
        ("msg=\"token=abc123 sent\"", "msg=\"token=[redacted] sent\""),
        ("a=b=secret=abc123", "a=b=secret=[redacted]"),
        (
            "password=abc:pin=12 user=bob",
            "password=[redacted] user=bob",
        ),
    ] {
        assert_eq!(redact(text), expect, "{text}");
    }
    // Names that only look similar, and non-secret values under soft names.
    for text in [
        "max_tokens: 4096",
        "input_tokens=1200 output_tokens=350",
        "token_count = 17",
        "key_id: primary",
        "secret_ref = account-42",
        "public_key: MFkwEwYHKoZIzj0CAQY",
        "password_changed_at: 2026-06-01",
        "has_secret: true",
        "keyboard=qwerty monkey=george author=ada tokenizer=bpe",
        "sort_key = name",
        "cache_key: user:42",
        "session_id=0198f3a2",
        "token: null",
        "api_key=[redacted]",
        "the key to success: practice",
    ] {
        assert_eq!(redact(text), text, "must not be touched");
    }
}

#[test]
fn a_secret_next_to_another_finding_is_still_hidden() {
    // Put together here so that no scanner takes the test for a leaked key.
    let random = ["aB3xK9mQ", "7zR2vT5w", "Y8pL4nD6", "sF1hJ0gC"].concat();
    let anthropic = format!("sk-ant-{}", "api03-Ab1Cd2Ef3Gh4Ij5Kl6Mn7Op8Qr9St0Uv");

    // An empty token takes the next name as its value; the password follows.
    for text in [
        "config:\n  token:\n  password: hunter2".to_string(),
        "GET https://x.test/cb?token= password: hunter2".to_string(),
        format!("a=\"token=\" {anthropic} password=hunter2\""),
        format!("password=\"{anthropic} hunter2\""),
    ] {
        let shown = redact(&text);
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(!shown.contains(&anthropic), "{shown}");
    }

    // A small finding inside a random token does not uncover the rest of it.
    let shown = redact(&format!("https://x.test/{random}/pin=1"));
    assert!(!shown.contains(&random), "{shown}");
    assert!(shown.ends_with("pin=[redacted]"), "{shown}");

    // The name of a random value stays readable.
    assert_eq!(redact(&format!("api_key={random}")), "api_key=[redacted]");
}

#[test]
fn many_names_in_a_row_are_scanned_quickly() {
    let text = "pin=".repeat(50_000);
    let started = std::time::Instant::now();
    assert!(!redact(&text).contains("pin=pin="));
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}
