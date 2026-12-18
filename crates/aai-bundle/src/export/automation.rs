//! Scrubbing a workflow definition for export.

use super::Ctx;
use crate::error::{BundleError, BundleResult};
use crate::model::{PlaceholderKind, fill_marker, ref_marker};
use crate::scrub::{looks_like_local_path, looks_secret, sensitive_name};
use aai_automation::WorkflowSpec;
use serde_json::Value;

/// Nesting deeper than this is not exported (the import limit is lower still).
const MAX_DEPTH: usize = 64;

/// The definition as JSON with the company id, webhook token and webhook
/// secret reference removed, the workflow disabled, ids of exported records
/// replaced by `<<aai-ref:KEY>>` and every other id, secret-looking value
/// and local path replaced by `<<aai-fill:KEY>>`.
pub(super) fn scrub_spec(ctx: &mut Ctx, key: &str, spec: &WorkflowSpec) -> BundleResult<Value> {
    let mut v = serde_json::to_value(spec)?;
    let Value::Object(obj) = &mut v else {
        return Err(BundleError::rejected(
            "a workflow definition did not serialize to an object",
        ));
    };
    obj.insert("company".into(), Value::Null);
    obj.insert("enabled".into(), Value::Bool(false));
    if let Some(Value::Object(trigger)) = obj.get_mut("trigger")
        && trigger.get("type").and_then(Value::as_str) == Some("webhook")
    {
        trigger.insert("token".into(), Value::String(String::new()));
        if trigger.get("secret_ref").is_some_and(|s| !s.is_null()) {
            ctx.notes.push(format!(
                "automation {key}: the webhook signing secret reference was left out; \
                 set one after import"
            ));
        }
        trigger.insert("secret_ref".into(), Value::Null);
    }
    walk(ctx, key, &mut v, None, 0)?;
    Ok(v)
}

fn walk(
    ctx: &mut Ctx,
    owner: &str,
    v: &mut Value,
    field: Option<&str>,
    depth: usize,
) -> BundleResult<()> {
    if depth > MAX_DEPTH {
        return Err(BundleError::rejected(format!(
            "automation {owner} is nested more than {MAX_DEPTH} levels deep"
        )));
    }
    match v {
        Value::Object(map) => {
            for (k, child) in map.iter_mut() {
                walk(ctx, owner, child, Some(k.as_str()), depth + 1)?;
            }
        }
        Value::Array(items) => {
            for child in items.iter_mut() {
                walk(ctx, owner, child, field, depth + 1)?;
            }
        }
        Value::String(s) if !s.is_empty() => {
            if let Some(replacement) = replace_string(ctx, owner, s, field) {
                *s = replacement;
            }
        }
        _ => {}
    }
    Ok(())
}

fn replace_string(ctx: &mut Ctx, owner: &str, s: &str, field: Option<&str>) -> Option<String> {
    let at = field.map_or_else(String::new, |f| format!(" (field \"{f}\")"));
    let trimmed = s.trim();
    if let Some(k) = ctx.keys.key_of(trimmed) {
        return Some(ref_marker(k));
    }
    if uuid::Uuid::parse_str(trimmed).is_ok() {
        let key = ctx.placeholders.add(
            owner,
            PlaceholderKind::ExternalId,
            format!(
                "automation {owner}{at}: the id of an item in this installation \
                 (an account, project, channel or similar) that is not part of the bundle"
            ),
            true,
        );
        return Some(fill_marker(&key));
    }
    if field.is_some_and(sensitive_name) || looks_secret(s) {
        let key = ctx.placeholders.add(
            owner,
            PlaceholderKind::SensitiveValue,
            format!("automation {owner}{at}: a value that looked secret was removed"),
            true,
        );
        return Some(fill_marker(&key));
    }
    if !trimmed.contains(char::is_whitespace) && looks_like_local_path(trimmed) {
        let key = ctx.placeholders.add(
            owner,
            PlaceholderKind::LocalPath,
            format!("automation {owner}{at}: a folder or file on this computer"),
            true,
        );
        return Some(fill_marker(&key));
    }
    let cleaned = ctx.text(&format!("automation {owner}{at}"), s);
    (cleaned != s).then_some(cleaned)
}
