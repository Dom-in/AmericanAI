//! `{{ path }}` substitution for action parameters.
//!
//! Deliberately not a template *language*: a placeholder holds one field path
//! and nothing else. No expressions, filters, loops or includes, so a workflow
//! definition can never execute code through its parameters.
//!
//! * `"{{ trigger.payload.issue.title }}"` — a string that is exactly one
//!   placeholder is replaced by the referenced JSON value with its type intact
//!   (numbers stay numbers, objects stay objects).
//! * `"Issue #{{ payload.number }}: {{ payload.title }}"` — placeholders mixed
//!   with text are rendered into the string (strings verbatim, `null` as empty,
//!   everything else as compact JSON).
//! * `{{ path? }}` — optional: a missing field becomes `null` / empty instead of
//!   failing the step.
//!
//! A placeholder whose field is missing (and is not marked optional) is an
//! error: silently sending a half-filled request to an action is worse than
//! failing the step with a message naming the field.

use crate::path::Path;
use serde_json::Value;
use thiserror::Error;

/// Nesting limit for parameter documents; deeper values are rejected rather than recursed into.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TemplateError {
    #[error("template syntax error in {at}: {message}")]
    Syntax { at: String, message: String },
    #[error("template field `{path}` is missing (in {at})")]
    Missing { at: String, path: String },
    #[error("parameters are nested deeper than {MAX_DEPTH} levels")]
    TooDeep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Field { path: Path, optional: bool },
}

/// Split a string into literal text and placeholders.
pub fn parse_template(src: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut rest = src;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            parts.push(Part::Text(rest[..open].to_string()));
        }
        let after = &rest[open + 2..];
        let close = after
            .find("}}")
            .ok_or_else(|| "'{{' without a closing '}}'".to_string())?;
        let mut inner = after[..close].trim();
        let optional = inner.ends_with('?');
        if optional {
            inner = inner[..inner.len() - 1].trim_end();
        }
        let path = Path::parse(inner).map_err(|e| format!("in '{{{{ {inner} }}}}': {e}"))?;
        parts.push(Part::Field { path, optional });
        rest = &after[close + 2..];
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest.to_string()));
    }
    Ok(parts)
}

/// Render one string against a context document.
pub fn render_str(src: &str, ctx: &Value) -> Result<Value, TemplateError> {
    render_str_at(src, ctx, "$")
}

fn render_str_at(src: &str, ctx: &Value, at: &str) -> Result<Value, TemplateError> {
    if !src.contains("{{") {
        return Ok(Value::String(src.to_string()));
    }
    let parts = parse_template(src).map_err(|message| TemplateError::Syntax {
        at: at.to_string(),
        message,
    })?;
    let resolve = |path: &Path, optional: bool| -> Result<Value, TemplateError> {
        match path.lookup(ctx) {
            Some(v) => Ok(v.clone()),
            None if optional => Ok(Value::Null),
            None => Err(TemplateError::Missing {
                at: at.to_string(),
                path: path.to_string(),
            }),
        }
    };
    if let [Part::Field { path, optional }] = parts.as_slice() {
        return resolve(path, *optional);
    }
    let mut out = String::new();
    for part in &parts {
        match part {
            Part::Text(t) => out.push_str(t),
            Part::Field { path, optional } => match resolve(path, *optional)? {
                Value::String(s) => out.push_str(&s),
                Value::Null => {}
                other => out.push_str(&other.to_string()),
            },
        }
    }
    Ok(Value::String(out))
}

/// Render every string inside a JSON document (object keys are left alone).
pub fn render_value(value: &Value, ctx: &Value) -> Result<Value, TemplateError> {
    render_inner(value, ctx, "$", 0)
}

fn render_inner(
    value: &Value,
    ctx: &Value,
    at: &str,
    depth: usize,
) -> Result<Value, TemplateError> {
    if depth > MAX_DEPTH {
        return Err(TemplateError::TooDeep);
    }
    Ok(match value {
        Value::String(s) => render_str_at(s, ctx, at)?,
        Value::Array(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| render_inner(v, ctx, &format!("{at}[{i}]"), depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    Ok((
                        k.clone(),
                        render_inner(v, ctx, &format!("{at}.{k}"), depth + 1)?,
                    ))
                })
                .collect::<Result<_, TemplateError>>()?,
        ),
        other => other.clone(),
    })
}

/// A placeholder found while scanning a parameter document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundField {
    /// Where in the document the placeholder is (`$.title`, `$.labels[0]`).
    pub at: String,
    pub path: Path,
}

/// Collect every placeholder in a document, plus every syntax error, without
/// rendering. Used for save-time validation.
pub fn scan(value: &Value) -> (Vec<FoundField>, Vec<TemplateError>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    scan_inner(value, "$", 0, &mut found, &mut errors);
    (found, errors)
}

fn scan_inner(
    value: &Value,
    at: &str,
    depth: usize,
    found: &mut Vec<FoundField>,
    errors: &mut Vec<TemplateError>,
) {
    if depth > MAX_DEPTH {
        errors.push(TemplateError::TooDeep);
        return;
    }
    match value {
        Value::String(s) if s.contains("{{") => match parse_template(s) {
            Ok(parts) => found.extend(parts.into_iter().filter_map(|p| match p {
                Part::Field { path, .. } => Some(FoundField {
                    at: at.to_string(),
                    path,
                }),
                Part::Text(_) => None,
            })),
            Err(message) => errors.push(TemplateError::Syntax {
                at: at.to_string(),
                message,
            }),
        },
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                scan_inner(v, &format!("{at}[{i}]"), depth + 1, found, errors);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                scan_inner(v, &format!("{at}.{k}"), depth + 1, found, errors);
            }
        }
        _ => {}
    }
}

/// Whether a string contains a placeholder (its final type is then unknown until run time).
pub fn is_templated(s: &str) -> bool {
    s.contains("{{")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> Value {
        json!({
            "trigger": {"payload": {"number": 42, "title": "Crash on start", "labels": ["bug", "p1"], "meta": {"a": 1}, "none": null}},
            "steps": {"create-task": {"output": {"id": "T-1"}}}
        })
    }

    #[test]
    fn whole_string_placeholder_keeps_the_json_type() {
        assert_eq!(
            render_str("{{ trigger.payload.number }}", &ctx()).unwrap(),
            json!(42)
        );
        assert_eq!(
            render_str("{{trigger.payload.labels}}", &ctx()).unwrap(),
            json!(["bug", "p1"])
        );
        assert_eq!(
            render_str("{{ trigger.payload.meta }}", &ctx()).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            render_str("{{ trigger.payload.none }}", &ctx()).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn mixed_text_is_rendered_into_a_string() {
        let got = render_str("#{{ trigger.payload.number }}: {{ trigger.payload.title }} {{ trigger.payload.labels }}{{ trigger.payload.none }}", &ctx()).unwrap();
        assert_eq!(got, json!("#42: Crash on start [\"bug\",\"p1\"]"));
    }

    #[test]
    fn plain_strings_pass_through_untouched() {
        assert_eq!(
            render_str("no placeholders } here {", &ctx()).unwrap(),
            json!("no placeholders } here {")
        );
    }

    #[test]
    fn missing_field_is_an_error_naming_the_field_and_location() {
        let doc = json!({"a": {"b": ["x", "{{ trigger.payload.nope }}"]}});
        let err = render_value(&doc, &ctx()).unwrap_err();
        assert_eq!(
            err,
            TemplateError::Missing {
                at: "$.a.b[1]".into(),
                path: "trigger.payload.nope".into()
            }
        );
    }

    #[test]
    fn optional_marker_tolerates_missing_fields() {
        assert_eq!(
            render_str("{{ trigger.payload.nope? }}", &ctx()).unwrap(),
            Value::Null
        );
        assert_eq!(
            render_str("x{{ trigger.payload.nope ? }}y", &ctx()).unwrap(),
            json!("xy")
        );
    }

    #[test]
    fn nested_documents_are_rendered_recursively() {
        let doc = json!({"title": "{{ trigger.payload.title }}", "n": 5, "refs": [{"task": "{{ steps.create-task.output.id }}"}], "flag": true});
        assert_eq!(
            render_value(&doc, &ctx()).unwrap(),
            json!({"title": "Crash on start", "n": 5, "refs": [{"task": "T-1"}], "flag": true})
        );
    }

    #[test]
    fn syntax_errors_are_reported_not_panicked() {
        for bad in [
            "{{ a",
            "{{ }}",
            "{{ a b }}",
            "{{ a.(b) }}",
            "{{ 1 + 1 }}",
            "{{ system('x') }}",
            "{{ a | upper }}",
        ] {
            assert!(
                matches!(render_str(bad, &ctx()), Err(TemplateError::Syntax { .. })),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn substituted_values_are_never_re_expanded() {
        // A payload that itself contains template syntax must come through as data.
        let ctx = json!({"payload": {"title": "{{ steps.secret.output }}"}});
        assert_eq!(
            render_str("T: {{ payload.title }}", &ctx).unwrap(),
            json!("T: {{ steps.secret.output }}")
        );
    }

    #[test]
    fn scan_collects_fields_and_errors() {
        let doc =
            json!({"a": "{{ payload.x }} and {{ steps.s.output }}", "b": ["{{ broken"], "c": 1});
        let (found, errors) = scan(&doc);
        assert_eq!(
            found.iter().map(|f| f.path.to_string()).collect::<Vec<_>>(),
            ["payload.x", "steps.s.output"]
        );
        assert_eq!(found[0].at, "$.a");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn absurd_nesting_is_rejected() {
        let mut v = json!("x");
        for _ in 0..100 {
            v = json!([v]);
        }
        assert_eq!(
            render_value(&v, &ctx()).unwrap_err(),
            TemplateError::TooDeep
        );
    }
}
