//! Secrets and backups.
//!
//! Secret values live in the OS credential store; the database holds only
//! references to them, so a database copy contains no secret by design. This
//! module does two things on top of that:
//!
//! - it lists the secret *references* a database contains, so that after a
//!   restore on another machine the application can tell the user exactly
//!   which credentials must be entered again;
//! - it scans text columns for values that *look like* credentials (someone
//!   pasted an API key into a chat or a task description). Such a value would
//!   be carried into a backup like any other text, so the backup report warns
//!   about it. The scan reports table, column and a row count, never the value.
//!
//! There is deliberately no way to export secret values from here.

use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};

use crate::control::Control;
use crate::dbfile::{TableInfo, list_tables, quote_ident};
use crate::error::BackupResult;

/// A reference to a secret held outside the database.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SecretReference {
    /// Name of the entry in the credential store.
    pub reference: String,
    /// Where the reference was found, as `table.column`.
    pub source: String,
    /// Id of the row holding the reference (account id, server id), when the table has an `id` column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    /// Human-readable name of that row (`display_name` / `name`), for the "re-enter this key" prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The row's `provider`, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// Text in the database that looks like a credential.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SecretFinding {
    pub table: String,
    pub column: String,
    /// What it looks like, e.g. `openai_style_api_key`.
    pub detector: String,
    /// Number of rows with at least one match.
    pub rows: u64,
}

/// Result of inspecting a database copy for secret-related content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretInspection {
    pub references: Vec<SecretReference>,
    pub findings: Vec<SecretFinding>,
}

/// Column names that hold a credential-store reference.
fn is_reference_column(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "secret_ref"
        || n == "token_ref"
        || n.ends_with("_secret_ref")
        || n.ends_with("_token_ref")
        || n.ends_with("_key_ref")
}

/// Inspect every ordinary table. Reference columns and JSON documents are
/// always examined; the look-alike scan of all text runs when `scan_values`.
pub(crate) async fn inspect(
    pool: &SqlitePool,
    scan_values: bool,
    control: &Control,
) -> BackupResult<SecretInspection> {
    let mut references: BTreeSet<SecretReference> = BTreeSet::new();
    let mut findings: BTreeMap<(String, String, &'static str), u64> = BTreeMap::new();
    for table in list_tables(pool).await? {
        control.check()?;
        if table.name == "_sqlx_migrations" || table.columns.is_empty() {
            continue;
        }
        inspect_table(
            pool,
            &table,
            scan_values,
            control,
            &mut references,
            &mut findings,
        )
        .await?;
    }
    Ok(SecretInspection {
        references: references.into_iter().collect(),
        findings: findings
            .into_iter()
            .map(|((table, column, detector), rows)| SecretFinding {
                table,
                column,
                detector: detector.to_string(),
                rows,
            })
            .collect(),
    })
}

/// The names of the credential-store entries a live database refers to.
pub async fn secret_references(pool: &SqlitePool) -> BackupResult<BTreeSet<String>> {
    let found = inspect(pool, false, &Control::new()).await?;
    Ok(found.references.into_iter().map(|r| r.reference).collect())
}

async fn inspect_table(
    pool: &SqlitePool,
    table: &TableInfo,
    scan_values: bool,
    control: &Control,
    references: &mut BTreeSet<SecretReference>,
    findings: &mut BTreeMap<(String, String, &'static str), u64>,
) -> BackupResult<()> {
    let has = |c: &str| table.columns.iter().any(|x| x.eq_ignore_ascii_case(c));
    let text_or_null = |c: &str| {
        format!(
            "CASE WHEN typeof({q}) = 'text' THEN {q} END",
            q = quote_ident(c)
        )
    };
    let optional = |c: Option<&str>| c.map(text_or_null).unwrap_or_else(|| "NULL".to_string());
    let label_column = ["display_name", "name", "title"]
        .into_iter()
        .find(|c| has(c));

    let mut select = vec![
        optional(has("id").then_some("id")),
        optional(label_column),
        optional(has("provider").then_some("provider")),
    ];
    select.extend(table.columns.iter().map(|c| text_or_null(c)));
    let sql = format!(
        "SELECT {} FROM {}",
        select.join(", "),
        quote_ident(&table.name)
    );

    let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch(pool);
    let mut seen = 0u64;
    while let Some(row) = rows.try_next().await? {
        seen += 1;
        if seen.is_multiple_of(4096) {
            control.check()?;
        }
        let owner_id: Option<String> = row.try_get(0)?;
        let label: Option<String> = row.try_get(1)?;
        let provider: Option<String> = row.try_get(2)?;
        for (i, column) in table.columns.iter().enumerate() {
            let value: Option<&str> = row.try_get(i + 3)?;
            let Some(value) = value else { continue };
            let mut add = |reference: String| {
                if !reference.is_empty() {
                    references.insert(SecretReference {
                        reference,
                        source: format!("{}.{}", table.name, column),
                        owner_id: owner_id.clone(),
                        label: label.clone(),
                        provider: provider.clone(),
                    });
                }
            };
            if is_reference_column(column) {
                add(value.to_string());
                continue;
            }
            if may_hold_json_references(value)
                && let Ok(doc) = serde_json::from_str::<serde_json::Value>(value)
            {
                let mut found = Vec::new();
                json_references(&doc, &mut found);
                found.into_iter().for_each(&mut add);
            }
            if scan_values && let Some(detector) = looks_like_secret(value) {
                *findings
                    .entry((table.name.clone(), column.clone(), detector))
                    .or_default() += 1;
            }
        }
    }
    Ok(())
}

fn may_hold_json_references(text: &str) -> bool {
    (text.starts_with('{') || text.starts_with('['))
        && (text.contains("secret_ref")
            || text.contains("token_ref")
            || text.contains("\"reference\"")
            || text.contains("\"bearer\""))
}

/// Secret references inside a JSON document, in the shapes the application
/// persists: `{"secret_ref": "<ref>"}` / `{"token_ref": "<ref>"}` fields,
/// `{"kind": "secret", "reference": "<ref>"}` template parts and
/// `{"kind": "bearer", "token": "<ref>"}` authentication blocks.
fn json_references(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            let kind = map.get("kind").and_then(|k| k.as_str());
            for (key, child) in map {
                let is_ref = match (key.as_str(), kind) {
                    (k, _) if is_reference_column(k) => true,
                    ("reference", Some("secret")) => true,
                    ("token", Some("bearer")) => true,
                    _ => false,
                };
                match child.as_str() {
                    Some(s) if is_ref => out.push(s.to_string()),
                    _ => json_references(child, out),
                }
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| json_references(v, out)),
        _ => {}
    }
}

struct Detector {
    name: &'static str,
    prefix: &'static str,
    /// Minimum number of `tail` characters that must follow the prefix.
    min_tail: usize,
    tail: fn(char) -> bool,
    /// The prefix must not be preceded by a letter or digit.
    word_start: bool,
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn upper_alnum(c: char) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

fn bearer_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '-' | '=')
}

const DETECTORS: &[Detector] = &[
    Detector {
        name: "anthropic_api_key",
        prefix: "sk-ant-",
        min_tail: 20,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "openai_style_api_key",
        prefix: "sk-",
        min_tail: 32,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "github_token",
        prefix: "ghp_",
        min_tail: 30,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "github_token",
        prefix: "gho_",
        min_tail: 30,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "github_token",
        prefix: "ghu_",
        min_tail: 30,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "github_token",
        prefix: "ghs_",
        min_tail: 30,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "github_token",
        prefix: "github_pat_",
        min_tail: 30,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "gitlab_token",
        prefix: "glpat-",
        min_tail: 20,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "slack_token",
        prefix: "xoxb-",
        min_tail: 20,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "slack_token",
        prefix: "xoxp-",
        min_tail: 20,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "aws_access_key_id",
        prefix: "AKIA",
        min_tail: 16,
        tail: upper_alnum,
        word_start: true,
    },
    Detector {
        name: "google_api_key",
        prefix: "AIza",
        min_tail: 35,
        tail: token_char,
        word_start: true,
    },
    Detector {
        name: "bearer_token",
        prefix: "Bearer ",
        min_tail: 30,
        tail: bearer_char,
        word_start: false,
    },
];

/// Name of the first credential pattern `text` matches, if any.
pub fn looks_like_secret(text: &str) -> Option<&'static str> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----") {
        return Some("private_key");
    }
    DETECTORS
        .iter()
        .find(|d| matches_detector(text, d))
        .map(|d| d.name)
}

fn matches_detector(text: &str, d: &Detector) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find(d.prefix) {
        let start = from + pos;
        let after = start + d.prefix.len();
        let boundary = !d.word_start
            || text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
        if boundary && text[after..].chars().take_while(|c| (d.tail)(*c)).count() >= d.min_tail {
            return true;
        }
        from = after;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_credential_shapes() {
        let cases = [
            (
                "my key is sk-ant-REDACTEDREDACTEDREDACTED0000 ok",
                "anthropic_api_key",
            ),
            (
                "sk-proj-abcdefghijklmnopqrstuvwxyzABCDEF0123456789",
                "openai_style_api_key",
            ),
            (
                "token=ghp_0123456789abcdefghijABCDEFGHIJ0123456789",
                "github_token",
            ),
            ("glpat-abcdefghij0123456789", "gitlab_token"),
            ("AKIAIOSFODNN7EXAMPLE", "aws_access_key_id"),
            (
                "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.e30.abc",
                "bearer_token",
            ),
            (
                "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
                "private_key",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(looks_like_secret(text), Some(expected), "{text}");
        }
    }

    #[test]
    fn ordinary_text_is_not_flagged() {
        for text in [
            "Please finish the task-management refactor",
            "ask-me-anything session about the risk-register",
            "sk-short",
            "the desk-based team met",
            "Bearer of bad news",
            "id 0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b",
            "",
        ] {
            assert_eq!(looks_like_secret(text), None, "{text}");
        }
    }

    #[test]
    fn finds_references_in_persisted_json_shapes() {
        let doc = serde_json::json!({
            "kind": "http",
            "auth": {"kind": "bearer", "token": "mcp-github"},
            "headers": {"X-Key": [{"kind": "text", "text": "pre"}, {"kind": "secret", "reference": "mcp-header"}]},
            "trigger": {"kind": "webhook", "secret_ref": "hook-1"},
            "token": "not-a-ref-without-bearer-kind"
        });
        let mut found = Vec::new();
        json_references(&doc, &mut found);
        found.sort();
        assert_eq!(found, vec!["hook-1", "mcp-github", "mcp-header"]);
    }

    #[tokio::test]
    async fn lists_account_references_and_flags_pasted_keys() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO provider_accounts (id, provider, display_name, auth_method, secret_ref, created_at, updated_at)
             VALUES ('acc-1', 'anthropic', 'Work key', 'api_key', 'account:acc-1', 't', 't'),
                    ('acc-2', 'ollama', 'Local', 'none', NULL, 't', 't')",
        )
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mcp_servers (id, name, slug, transport, scope, trust, tool_defaults, created_at, updated_at)
             VALUES ('srv-1', 'GitHub', 'gh', ?, '{}', 'standard', '{}', 't', 't')",
        )
        .bind(r#"{"kind":"http","url":"https://x","auth":{"kind":"bearer","token":"mcp:gh"}}"#)
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query("INSERT INTO companies (id, name, description, created_at, updated_at) VALUES ('c', 'Acme', ?, 't', 't')")
            .bind("use sk-proj-abcdefghijklmnopqrstuvwxyzABCDEF0123456789 for now")
            .execute(db.pool())
            .await
            .unwrap();

        let found = inspect(db.pool(), true, &Control::new()).await.unwrap();
        assert_eq!(
            found.references,
            vec![
                SecretReference {
                    reference: "account:acc-1".into(),
                    source: "provider_accounts.secret_ref".into(),
                    owner_id: Some("acc-1".into()),
                    label: Some("Work key".into()),
                    provider: Some("anthropic".into()),
                },
                SecretReference {
                    reference: "mcp:gh".into(),
                    source: "mcp_servers.transport".into(),
                    owner_id: Some("srv-1".into()),
                    label: Some("GitHub".into()),
                    provider: None,
                },
            ]
        );
        assert_eq!(
            found.findings,
            vec![SecretFinding {
                table: "companies".into(),
                column: "description".into(),
                detector: "openai_style_api_key".into(),
                rows: 1
            }]
        );

        let without_scan = inspect(db.pool(), false, &Control::new()).await.unwrap();
        assert!(without_scan.findings.is_empty());
        assert_eq!(without_scan.references.len(), 2);
    }
}
