//! Redaction and secret scanning, including the measured error rates of the
//! entropy heuristic.
//!
//! Sample credentials are assembled at run time from harmless pieces, so this
//! file contains nothing a secret scanner (ours or anyone's) would flag.

use crate::redact::{
    Confidence, PATTERNS, Sensitivity, compiled_pattern_count, find_secrets, is_sensitive_name,
    looks_random, redact, redact_json, sensitivity_of_name, shannon_entropy,
};
use crate::secret::REDACTED;
use serde_json::json;

/// Deterministic generator (xorshift64*), so the measured rates are reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
    fn string(&mut self, alphabet: &str, len: usize) -> String {
        let a: Vec<char> = alphabet.chars().collect();
        (0..len).map(|_| a[self.below(a.len())]).collect()
    }
}

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const HEX: &str = "0123456789abcdef";

fn alnum() -> String {
    format!("{LOWER}{UPPER}{DIGITS}")
}

fn sample(prefix: &str, alphabet: &str, len: usize, seed: u64) -> String {
    format!("{prefix}{}", Rng(seed).string(alphabet, len))
}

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
            let hit = findings.iter().find(|f| {
                text[f.start..f.end].contains(secret.as_str())
                    || secret.contains(&text[f.start..f.end])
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
fn name_classification() {
    for name in [
        "password",
        "Password",
        "db_password",
        "userPassword",
        "passwd",
        "pwd",
        "secret",
        "client_secret",
        "clientSecret",
        "pin",
        "passphrase",
        "credentials",
    ] {
        assert_eq!(sensitivity_of_name(name), Sensitivity::Always, "{name}");
    }
    for name in [
        "token",
        "access_token",
        "accessToken",
        "refresh-token",
        "api_key",
        "apiKey",
        "APIKey",
        "API_KEY",
        "x-api-key",
        "private_key",
        "authorization",
        "Authorization",
        "cookie",
        "set-cookie",
        "signature",
        "session",
        "auth",
        "bearer",
        "tokens",
        "api_keys",
        "license_key",
        "encryptionKey",
        "SSH_KEY",
        "hmac_key",
    ] {
        assert_eq!(sensitivity_of_name(name), Sensitivity::Text, "{name}");
    }
    for name in [
        "name",
        "id",
        "keyboard",
        "monkey",
        "tokenizer",
        "author",
        "max_tokens",
        "token_count",
        "input_tokens_total",
        "key_id",
        "keyId",
        "secret_ref",
        "secret_name",
        "password_policy",
        "password_changed_at",
        "has_password",
        "public_key",
        "publicKey",
        "session_id",
        "idempotency_key",
        "sort_key",
        // A bare `key` names a lookup, not a credential.
        "key",
        "keys",
        "Key",
        "hotkey",
        "object_key",
        "dedupe_key",
        "group_key",
        "primary_key",
        "partition_key",
        "",
        "pinned",
        "spin",
    ] {
        assert!(!is_sensitive_name(name), "{name}");
    }
}

#[test]
fn json_documents_are_redacted_by_field_name_and_by_value() {
    let leaked = sample("ghp_", &alnum(), 36, 99);
    let input = json!({
        "user": "ada",
        "password": "hunter2",
        "pin": 451,
        "api_key": "abc123",
        "apiKey": null,
        "token": { "value": "abc", "expires": 3600 },
        "keys": ["k1", "k2"],
        "max_tokens": 4096,
        "token_count": 17,
        "public_key": "MFkwEwYHKoZIzj0CAQY",
        "secret_ref": "account-42",
        "has_secret": true,
        "nested": { "deep": [{ "clientSecret": "s" }, { "comment": format!("pasted {leaked} here") }, 5, null, true] },
        "argv": ["--password=hunter2", "--verbose"],
    });
    let out = redact_json(&input);
    assert_eq!(
        out,
        json!({
            "user": "ada",
            "password": "[redacted]",
            "pin": "[redacted]",
            "api_key": "[redacted]",
            "apiKey": null,
            "token": "[redacted]",
            "keys": ["k1", "k2"],
            "max_tokens": 4096,
            "token_count": 17,
            "public_key": "MFkwEwYHKoZIzj0CAQY",
            "secret_ref": "account-42",
            "has_secret": true,
            "nested": { "deep": [{ "clientSecret": "[redacted]" }, { "comment": "pasted [redacted] here" }, 5, null, true] },
            "argv": ["--password=[redacted]", "--verbose"],
        })
    );
    // Idempotent, and the input is not modified.
    assert_eq!(redact_json(&out), out);
    assert_eq!(input["password"], "hunter2");
    // Scalars and deep nesting.
    assert_eq!(redact_json(&json!(leaked)), json!(REDACTED));
    assert_eq!(redact_json(&json!(42)), json!(42));
    let mut deep = json!("hunter2");
    for _ in 0..200 {
        deep = json!([deep]);
    }
    assert!(
        !redact_json(&deep).to_string().contains("hunter2"),
        "over-deep documents are cut, not passed through"
    );
}

#[test]
fn ordinary_text_is_left_alone() {
    for text in [
        "",
        "The quick brown fox jumps over the lazy dog.",
        "Task 0198f3a2-7c4e-7b1a-9d2f-3e5a6b7c8d9e moved to in_progress by employee 0198f3a2-7c4e-7b1a-9d2f-000000000001",
        "commit 3f786850e387550fdab836ed7e6dc881de23001b on branch feature/add-audit-trail",
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "C:\\Users\\dev\\projects\\americanai\\crates\\aai-security\\src\\audit\\chain.rs:42:17",
        "crates/aai-security/src/tests/redact.rs",
        "2026-06-01T09:00:00.000000Z INFO aai_tools::registry: tool=fs.read duration_ms=12 outcome=success",
        "GET https://api.example.com/v1/models?limit=100&after=model_abc 200 OK",
        "cargo build --release --target x86_64-pc-windows-msvc -p aai-security",
        "error[E0308]: mismatched types: expected `Option<String>`, found `&str`",
        "fn handle_incoming_request_with_retry_and_backoff(request: HttpRequest) -> Result<Response, Error>",
        "AbstractSingletonProxyFactoryBeanGeneratorImplementation",
        "Monthly budget is $1,250.00; spent 37.5% (USD 468.75) across 3 accounts",
        "Ada Lovelace <ada@example.com> approved request 42",
    ] {
        assert_eq!(redact(text), text);
        assert!(find_secrets(text).is_empty(), "{text}");
    }
}

#[test]
fn findings_are_sorted_disjoint_and_carry_no_secret_text() {
    let a = sample("ghp_", &alnum(), 36, 7);
    let b = sample("AKIA", "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 16, 8);
    let text = format!("first {a} then password=hunter2 then {b} and api_key={a}");
    let f = find_secrets(&text);
    assert_eq!(
        f.iter().map(|x| x.kind).collect::<Vec<_>>(),
        [
            "github_token",
            "named_value",
            "aws_access_key_id",
            "github_token"
        ]
    );
    assert!(f.windows(2).all(|w| w[0].end <= w[1].start));
    assert_eq!(&text[f[0].start..f[0].end], a);
    assert_eq!(&text[f[1].start..f[1].end], "hunter2");
    let debug = format!("{f:?}") + &serde_json::to_string(&f).unwrap();
    assert!(!debug.contains(&a) && !debug.contains("hunter2"));
    assert_eq!(
        redact(&text),
        "first [redacted] then password=[redacted] then [redacted] and api_key=[redacted]"
    );
    // Multi-byte text around a secret does not break slicing.
    let text = format!("clé « {a} » → ok ✓");
    assert_eq!(redact(&text), "clé « [redacted] » → ok ✓");
}

#[test]
fn entropy_helper_behaves() {
    assert_eq!(shannon_entropy(""), 0.0);
    assert_eq!(shannon_entropy("aaaaaaaa"), 0.0);
    assert!((shannon_entropy("abababab") - 1.0).abs() < 1e-9);
    assert!((shannon_entropy("abcdefgh") - 3.0).abs() < 1e-9);
    assert!(!looks_random("short1A"));
    assert!(
        !looks_random("3f786850e387550fdab836ed7e6dc881de23001b"),
        "hex is a stated blind spot"
    );
    assert!(!looks_random("0198f3a2-7c4e-7b1a-9d2f-3e5a6b7c8d9e"));
    assert!(looks_random("q7Rk2ZpL9vXw4NbT6yHc8MdF3sJg5AeU"));
}

const WORDS: &[&str] = &[
    "user",
    "account",
    "request",
    "response",
    "handler",
    "service",
    "factory",
    "manager",
    "controller",
    "repository",
    "config",
    "settings",
    "session",
    "message",
    "channel",
    "company",
    "employee",
    "task",
    "project",
    "workflow",
    "approval",
    "policy",
    "audit",
    "event",
    "model",
    "provider",
    "gateway",
    "router",
    "storage",
    "memory",
    "bridge",
    "device",
    "tool",
    "result",
    "error",
    "status",
    "index",
    "value",
    "buffer",
    "stream",
    "client",
    "server",
    "worker",
    "queue",
    "cache",
    "token",
    "parser",
    "builder",
    "visitor",
    "adapter",
    "version",
    "update",
    "create",
    "delete",
    "get",
    "set",
    "list",
    "find",
    "load",
    "save",
    "http",
    "json",
    "html",
    "utf8",
    "sha256",
    "v2",
    "x64",
    "id",
];

fn cap(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
        .unwrap_or_default()
}

/// Material that ordinarily appears in logs and audit details and is not secret.
fn benign(rng: &mut Rng, i: usize) -> String {
    let n = 3 + rng.below(5);
    let words: Vec<&str> = (0..n).map(|_| rng.pick(WORDS)).collect();
    match i % 8 {
        0 => format!(
            "{}-{}-{}-{}-{}",
            rng.string(HEX, 8),
            rng.string(HEX, 4),
            rng.string(HEX, 4),
            rng.string(HEX, 4),
            rng.string(HEX, 12)
        ),
        1 => {
            let len = if rng.below(2) == 0 { 40 } else { 64 };
            rng.string(HEX, len)
        }
        2 => format!("{}_{}", words.join("_"), rng.below(100)),
        3 => words.iter().map(|w| cap(w)).collect::<String>() + &rng.below(10).to_string(),
        4 => format!(
            "crates/aai-{}/src/{}/{}_{}.rs",
            words[0],
            words[1],
            words[2],
            rng.below(20)
        ),
        5 => format!(
            "https://{}.example.com/api/v{}/{}/{}/{}",
            words[0],
            1 + rng.below(3),
            words[1],
            rng.below(100_000),
            words[2]
        ),
        6 => format!(
            "{}-{}-{}.{}.{}-beta.{}",
            words[0],
            words[1],
            words[2],
            rng.below(10),
            rng.below(30),
            rng.below(10)
        ),
        _ => {
            format!(
                "{}{}{}",
                words[0],
                cap(words[1]),
                words[2..].iter().map(|w| cap(w)).collect::<String>()
            ) + &format!("V{}", rng.below(9))
        }
    }
}

/// Random key material in the encodings real secrets use.
fn secret_like(rng: &mut Rng, i: usize) -> String {
    let an = alnum();
    let len = 32 + rng.below(33);
    match i % 4 {
        0 => rng.string(&an, len),
        1 => rng.string(&format!("{an}-_"), len),
        2 => rng.string(&format!("{an}+/"), len),
        _ => {
            let short = 24 + rng.below(8);
            rng.string(&an, short)
        }
    }
}

fn flagged(text: &str) -> bool {
    find_secrets(text).iter().any(|f| f.kind == "high_entropy")
}

/// The numbers quoted in `redact.rs` and the README come from here.
#[test]
fn entropy_heuristic_error_rates_are_as_documented() {
    let mut rng = Rng(0x5EED_CAFE_F00D_1234);
    const N: usize = 2000;

    let benign_samples: Vec<String> = (0..N).map(|i| benign(&mut rng, i)).collect();
    let false_positives: Vec<&String> = benign_samples.iter().filter(|s| flagged(s)).collect();
    let fp_rate = false_positives.len() as f64 / N as f64;

    let secrets: Vec<String> = (0..N).map(|i| secret_like(&mut rng, i)).collect();
    let found = secrets.iter().filter(|s| flagged(s)).count();
    let recall = found as f64 / N as f64;
    let short: Vec<&String> = secrets.iter().filter(|s| s.len() < 32).collect();
    let short_recall = short.iter().filter(|s| flagged(s)).count() as f64 / short.len() as f64;

    // Base64 of ordinary text is NOT secret but looks random to any entropy
    // test. Reported separately: it is the known cost of the heuristic.
    let encoded: Vec<String> = (0..500)
        .map(|_| {
            let sentence: Vec<&str> = (0..6).map(|_| rng.pick(WORDS)).collect();
            data_encoding::BASE64
                .encode(format!("{} {}", sentence.join(" "), rng.below(1000)).as_bytes())
        })
        .collect();
    let encoded_rate = encoded.iter().filter(|s| flagged(s)).count() as f64 / encoded.len() as f64;

    println!(
        "entropy heuristic: false positives {:.2}% ({} of {N}); recall {:.2}% (24-31 chars: {:.2}%); base64 of text flagged {:.1}%",
        fp_rate * 100.0,
        false_positives.len(),
        recall * 100.0,
        short_recall * 100.0,
        encoded_rate * 100.0
    );
    assert!(
        fp_rate <= 0.01,
        "false-positive rate {fp_rate} above the documented 1%: {:?}",
        &false_positives[..false_positives.len().min(5)]
    );
    assert!(recall >= 0.97, "recall {recall} below the documented 97%");
    assert!(
        short_recall >= 0.90,
        "recall on 24-31 character secrets {short_recall} below the documented 90%"
    );

    // Lower-case hex secrets are invisible to the heuristic (stated limit).
    let hex_secrets = (0..200).filter(|_| flagged(&rng.string(HEX, 64))).count();
    assert_eq!(hex_secrets, 0);
}

/// `key` is the most common field name in ordinary documents (sort keys,
/// lookups, map entries, idempotency keys). Redacting it by name destroys the
/// audit trail's usefulness without protecting anything.
#[test]
fn bare_key_fields_are_not_redacted_by_name() {
    let input = json!({
        "key": "task_id",
        "sort": [{ "key": "created_at", "dir": "asc" }, { "key": "priority", "dir": "desc" }],
        "idempotency_key": "run-42-step-3",
        "keys": ["company_id", "employee_id"],
        "hotkey": "ctrl+shift+k",
        "object_key": "reports/q3.pdf",
        "dedupe_key": "invoice-2026-0017",
        "primary_key": "id",
        "partition_key": "company",
        "group_key": "department",
        "Key": "Escape",
    });
    assert_eq!(redact_json(&input), input);
    for text in [
        "key=task_id",
        "sort by key: created_at",
        "{\"key\": \"priority\"}",
        "idempotency_key=run-42-step-3",
    ] {
        assert_eq!(redact(text), text, "must not be touched");
    }
}

/// Credential-shaped names hide the value whatever it looks like, and
/// credential-shaped values are hidden whatever the field is called.
#[test]
fn credential_names_and_values_are_redacted() {
    let sk_short = format!("sk-{}", "a1B2c3D4e5F6g7H8i9J0k1L2"); // 24 unbroken alnum
    let bearer = format!("Bearer {}", "abcDEF123.ghiJKL456-mno");
    let pem = format!(
        "-----BEGIN RSA {} KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA {} KEY-----",
        "PRIVATE", "PRIVATE"
    );
    let input = json!({
        "api_key": "abc123",
        "x-api-key": "abc123",
        "client_secret": "s",
        "password": 1234,
        "token": "t",
        "Authorization": "Basic Zm9vOmJhcg",
        "cookie": "sid=abc",
        "set-cookie": "sid=abc; HttpOnly",
        "private_key": "-",
        "license_key": "ABCD-EFGH",
        "encryption_key": "k",
        "key": sk_short.clone(),
        "keys": [bearer.clone(), "plain"],
        "note": format!("pasted {pem} by mistake"),
        "headers": [
            { "name": "Authorization", "value": "short" },
            { "name": "Accept", "value": "application/json" },
        ],
        "env": [
            { "key": "OPENAI_API_KEY", "value": "abc" },
            { "key": "RUST_LOG", "value": "info" },
        ],
    });
    let out = redact_json(&input);
    let r = REDACTED;
    assert_eq!(
        out,
        json!({
            "api_key": r,
            "x-api-key": r,
            "client_secret": r,
            "password": r,
            "token": r,
            "Authorization": r,
            "cookie": r,
            "set-cookie": r,
            "private_key": r,
            "license_key": r,
            "encryption_key": r,
            "key": r,
            "keys": [format!("Bearer {r}"), "plain"],
            "note": format!("pasted {r} by mistake"),
            "headers": [
                { "name": "Authorization", "value": r },
                { "name": "Accept", "value": "application/json" },
            ],
            "env": [
                { "key": "OPENAI_API_KEY", "value": r },
                { "key": "RUST_LOG", "value": "info" },
            ],
        })
    );
    let text = out.to_string();
    for leaked in [
        sk_short.as_str(),
        "abcDEF123",
        "MIIEowIBAAKCAQEA",
        "Zm9vOmJhcg",
    ] {
        assert!(!text.contains(leaked), "{leaked} survived: {text}");
    }
    // A short unbroken sk- key in free text, and hyphenated prose that is not one.
    assert_eq!(
        redact(&format!("use {sk_short} here")),
        format!("use {r} here")
    );
    assert_eq!(redact("sk-learn-is-a-library"), "sk-learn-is-a-library");
}
