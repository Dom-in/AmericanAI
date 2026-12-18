//! The serialized bundle is searched for everything that must never leave
//! the installation.

mod common;

use aai_bundle::to_json;
use aai_security::{Confidence, find_secrets};
use common::{
    ANTHROPIC_KEY, GITHUB_TOKEN, Install, LOCAL_PATHS, PLAIN_SECRET_ARG, POSITIONAL_SECRET,
    SECRET_REFS, URL_PATH_TOKEN, seed,
};
use serde_json::Value;

/// Field names that would mean private state or credentials were exported.
const FORBIDDEN_FIELDS: &[&str] = &[
    "memory",
    "memories",
    "lessons",
    "transcript",
    "transcripts",
    "messages",
    "task_history",
    "tasks",
    "audit",
    "account",
    "accounts",
    "account_ids",
    "api_key",
    "password",
    "secret",
    "credentials",
    "device",
    "devices",
    "bridge",
    "file_roots",
    "status",
    "last_active_at",
    "created_at",
    "company_id",
];

/// Field names that may appear only with an empty, null or placeholder value.
const GUARDED_FIELDS: &[&str] = &["token", "secret_ref", "company", "account_id", "body"];

fn walk(v: &Value, path: &str, problems: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let here = format!("{path}.{k}");
                if FORBIDDEN_FIELDS.contains(&k.as_str()) {
                    problems.push(format!("forbidden field {here}"));
                }
                // `payload.company` is the exported company itself, not a reference.
                if GUARDED_FIELDS.contains(&k.as_str()) && here != "payload.company" {
                    let ok = match child {
                        Value::Null => true,
                        Value::String(s) => s.is_empty() || s.starts_with("<<aai-"),
                        _ => false,
                    };
                    if !ok {
                        problems.push(format!("guarded field {here} has a value: {child}"));
                    }
                }
                walk(child, &here, problems);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                walk(child, &format!("{path}[{i}]"), problems);
            }
        }
        Value::String(s) => {
            for f in find_secrets(s) {
                if f.confidence >= Confidence::Medium {
                    problems.push(format!("secret-looking text at {path}: {}", f.kind));
                }
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn serialized_bundle_contains_no_secrets_paths_or_source_ids() {
    let src = Install::new().await;
    let seeded = seed(&src).await;
    let out = src
        .bundle
        .export_company(seeded.company)
        .await
        .expect("export");
    let text = to_json(&out.bundle).expect("json");

    let mut needles: Vec<String> = vec![
        GITHUB_TOKEN.into(),
        ANTHROPIC_KEY.into(),
        PLAIN_SECRET_ARG.into(),
        POSITIONAL_SECRET.into(),
        URL_PATH_TOKEN.into(),
        "key=abc".into(),
        seeded.webhook_token.clone(),
        seeded.account_id.clone(),
        seeded.company.to_string(),
        seeded.other_company.to_string(),
        seeded.engineering.to_string(),
        seeded.ceo.to_string(),
        seeded.manager.to_string(),
        seeded.dev.to_string(),
        // Things of the other company.
        "Other Co".into(),
        "Outsider".into(),
        "Elsewhere".into(),
    ];
    needles.extend(SECRET_REFS.iter().map(|s| (*s).to_string()));
    for p in LOCAL_PATHS {
        needles.push(p.to_string());
        // As JSON escapes it.
        needles.push(p.replace('\\', "\\\\"));
        // Its distinctive last part.
        let last = p.rsplit('\\').next().unwrap_or(p);
        if last.len() >= 6 {
            needles.push(last.to_string());
        }
    }
    for n in &needles {
        assert!(!text.contains(n.as_str()), "the bundle contains {n:?}");
    }
    for drive in ["C:\\\\", "D:\\\\", "E:\\\\"] {
        assert!(
            !text.contains(drive),
            "the bundle contains a drive path {drive}"
        );
    }

    // Only this company's two skill assignments; the other company's is not exported.
    assert_eq!(out.bundle.payload.skills.len(), 2);
    let value: Value = serde_json::from_str(&text).unwrap();
    let mut problems = Vec::new();
    walk(&value["payload"], "payload", &mut problems);
    assert!(problems.is_empty(), "{problems:#?}");

    // The owner is told what was removed.
    assert!(
        out.notes.iter().any(|n| n.contains("secret or local path")),
        "{:?}",
        out.notes
    );
    assert!(
        out.notes
            .iter()
            .any(|n| n.contains("webhook signing secret")),
        "{:?}",
        out.notes
    );
    // And the bundle says what it needs back.
    let kinds: Vec<_> = out
        .bundle
        .payload
        .placeholders
        .iter()
        .map(|p| p.kind)
        .collect();
    use aai_bundle::PlaceholderKind as K;
    for k in [
        K::LocalPath,
        K::SecretReference,
        K::SensitiveValue,
        K::Url,
        K::ExternalId,
    ] {
        assert!(kinds.contains(&k), "no {k:?} placeholder in {kinds:?}");
    }
}

#[tokio::test]
async fn placeholder_descriptions_never_repeat_the_removed_value() {
    let src = Install::new().await;
    let seeded = seed(&src).await;
    let out = src.bundle.export_company(seeded.company).await.unwrap();
    for p in &out.bundle.payload.placeholders {
        for secret in [
            GITHUB_TOKEN,
            PLAIN_SECRET_ARG,
            LOCAL_PATHS[1],
            SECRET_REFS[0],
        ] {
            assert!(!p.description.contains(secret), "{p:?}");
        }
    }
}
