//! Name classification, JSON documents and findings.

use super::*;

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
