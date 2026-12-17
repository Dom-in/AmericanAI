//! Minimal JSON Schema validator.
//!
//! Tool arguments come from a model, so they are validated in code before a
//! tool sees them. Only the subset the tool schemas use is implemented, which
//! keeps the validator small enough to audit: `type` (string or list),
//! `required`, `properties`, `additionalProperties` (boolean), `enum`,
//! `items`, `minimum`/`maximum`, `minLength`/`maxLength`, `minItems`/`maxItems`.
//! Unknown keywords are ignored when validating but rejected by
//! [`check_schema`], so a tool cannot register a schema this validator would
//! silently under-enforce.

use serde_json::Value;

const SUPPORTED_KEYWORDS: &[&str] = &[
    "type",
    "required",
    "properties",
    "additionalProperties",
    "enum",
    "items",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "description",
    "default",
    "title",
];

const TYPES: &[&str] = &[
    "object", "array", "string", "integer", "number", "boolean", "null",
];

/// Verify that a tool's input schema only uses the supported subset and
/// describes an object. Returns a description of the first problem.
pub fn check_schema(schema: &Value) -> Result<(), String> {
    if schema.get("type").and_then(Value::as_str) != Some("object") {
        return Err("input schema must have \"type\": \"object\"".into());
    }
    check_node(schema, "")
}

fn check_node(schema: &Value, at: &str) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return Err(format!("schema at {at:?} must be an object"));
    };
    for key in obj.keys() {
        if !SUPPORTED_KEYWORDS.contains(&key.as_str()) {
            return Err(format!("unsupported schema keyword {key:?} at {at:?}"));
        }
    }
    match obj.get("type") {
        None => {}
        Some(Value::String(t)) if TYPES.contains(&t.as_str()) => {}
        Some(Value::Array(ts))
            if !ts.is_empty()
                && ts
                    .iter()
                    .all(|t| t.as_str().is_some_and(|t| TYPES.contains(&t))) => {}
        Some(other) => return Err(format!("invalid type {other} at {at:?}")),
    }
    if let Some(required) = obj.get("required") {
        let ok = required
            .as_array()
            .is_some_and(|r| r.iter().all(Value::is_string));
        if !ok {
            return Err(format!(
                "\"required\" at {at:?} must be an array of strings"
            ));
        }
    }
    if let Some(props) = obj.get("properties") {
        let Some(props) = props.as_object() else {
            return Err(format!("\"properties\" at {at:?} must be an object"));
        };
        for (name, sub) in props {
            check_node(sub, &format!("{at}/{name}"))?;
        }
    }
    if let Some(ap) = obj.get("additionalProperties")
        && !ap.is_boolean()
    {
        return Err(format!(
            "\"additionalProperties\" at {at:?} must be a boolean"
        ));
    }
    if let Some(e) = obj.get("enum")
        && !e.as_array().is_some_and(|a| !a.is_empty())
    {
        return Err(format!("\"enum\" at {at:?} must be a non-empty array"));
    }
    if let Some(items) = obj.get("items") {
        check_node(items, &format!("{at}/[]"))?;
    }
    for key in ["minimum", "maximum"] {
        if obj.get(key).is_some_and(|v| !v.is_number()) {
            return Err(format!("{key:?} at {at:?} must be a number"));
        }
    }
    for key in ["minLength", "maxLength", "minItems", "maxItems"] {
        if obj.get(key).is_some_and(|v| v.as_u64().is_none()) {
            return Err(format!("{key:?} at {at:?} must be a non-negative integer"));
        }
    }
    Ok(())
}

/// Validate `value` against `schema`. Returns every violation found, each
/// prefixed with a JSON-pointer-like location.
pub fn validate(schema: &Value, value: &Value) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    validate_node(schema, value, "", &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn here(at: &str) -> &str {
    if at.is_empty() { "(root)" } else { at }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if is_integer(n) => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_integer(n: &serde_json::Number) -> bool {
    n.is_i64()
        || n.is_u64()
        || n.as_f64()
            .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
}

fn matches_type(expected: &str, v: &Value) -> bool {
    match (expected, v) {
        ("object", Value::Object(_))
        | ("array", Value::Array(_))
        | ("string", Value::String(_))
        | ("boolean", Value::Bool(_))
        | ("null", Value::Null)
        | ("number", Value::Number(_)) => true,
        ("integer", Value::Number(n)) => is_integer(n),
        _ => false,
    }
}

fn validate_node(schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let Some(schema) = schema.as_object() else {
        return;
    };

    let type_ok = match schema.get("type") {
        Some(Value::String(t)) => matches_type(t, value),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .any(|t| matches_type(t, value)),
        _ => true,
    };
    if !type_ok {
        let expected = schema.get("type").map(Value::to_string).unwrap_or_default();
        errors.push(format!(
            "{}: expected {expected}, got {}",
            here(at),
            type_name(value)
        ));
        // Further checks would only produce noise for a value of the wrong type.
        return;
    }

    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        errors.push(format!(
            "{}: must be one of {}",
            here(at),
            Value::Array(allowed.clone())
        ));
    }

    match value {
        Value::Object(map) => {
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for name in required.iter().filter_map(Value::as_str) {
                    if !map.contains_key(name) {
                        errors.push(format!("{}: missing required property {name:?}", here(at)));
                    }
                }
            }
            let props = schema.get("properties").and_then(Value::as_object);
            let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
            for (name, v) in map {
                match props.and_then(|p| p.get(name)) {
                    Some(sub) => validate_node(sub, v, &format!("{at}/{name}"), errors),
                    None if closed => {
                        errors.push(format!("{}: unknown property {name:?}", here(at)))
                    }
                    None => {}
                }
            }
        }
        Value::Array(items) => {
            if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
                && (items.len() as u64) < min
            {
                errors.push(format!("{}: needs at least {min} items", here(at)));
            }
            if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
                && (items.len() as u64) > max
            {
                errors.push(format!("{}: allows at most {max} items", here(at)));
            }
            if let Some(sub) = schema.get("items") {
                for (i, v) in items.iter().enumerate() {
                    validate_node(sub, v, &format!("{at}/{i}"), errors);
                }
            }
        }
        Value::String(s) => {
            let len = s.chars().count() as u64;
            if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
                && len < min
            {
                errors.push(format!("{}: must be at least {min} characters", here(at)));
            }
            if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
                && len > max
            {
                errors.push(format!("{}: must be at most {max} characters", here(at)));
            }
        }
        Value::Number(n) => {
            if let (Some(v), Some(min)) =
                (n.as_f64(), schema.get("minimum").and_then(Value::as_f64))
                && v < min
            {
                errors.push(format!("{}: must be >= {min}", here(at)));
            }
            if let (Some(v), Some(max)) =
                (n.as_f64(), schema.get("maximum").and_then(Value::as_f64))
                && v > max
            {
                errors.push(format!("{}: must be <= {max}", here(at)));
            }
        }
        Value::Null | Value::Bool(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "required": ["path"],
            "additionalProperties": false,
            "properties": {
                "path": {"type": "string", "minLength": 1, "maxLength": 10},
                "mode": {"type": "string", "enum": ["a", "b"]},
                "count": {"type": "integer", "minimum": 1, "maximum": 5},
                "ratio": {"type": "number"},
                "flag": {"type": "boolean"},
                "tags": {"type": "array", "items": {"type": "string"}, "maxItems": 2},
                "opt": {"type": ["string", "null"]},
                "nested": {"type": "object", "required": ["x"], "properties": {"x": {"type": "integer"}}}
            }
        })
    }

    fn errs(v: Value) -> Vec<String> {
        validate(&schema(), &v).err().unwrap_or_default()
    }

    #[test]
    fn accepts_valid_arguments() {
        let v = json!({"path": "a.txt", "mode": "a", "count": 3, "ratio": 0.5, "flag": true,
                       "tags": ["x"], "opt": null, "nested": {"x": 1, "extra": "ok"}});
        assert_eq!(validate(&schema(), &v), Ok(()));
        assert!(
            errs(json!({"path": "a", "count": 2.0})).is_empty(),
            "2.0 is an integer value"
        );
    }

    #[test]
    fn rejects_wrong_root_type() {
        assert!(errs(json!("just a string"))[0].contains("expected \"object\""));
        assert!(!errs(json!(null)).is_empty());
        assert!(!errs(json!([1])).is_empty());
    }

    #[test]
    fn reports_missing_and_unknown_properties() {
        let e = errs(json!({"pth": "typo"}));
        assert!(
            e.iter()
                .any(|m| m.contains("missing required property \"path\"")),
            "{e:?}"
        );
        assert!(
            e.iter().any(|m| m.contains("unknown property \"pth\"")),
            "{e:?}"
        );
    }

    #[test]
    fn reports_type_enum_and_range_violations_with_paths() {
        let e = errs(
            json!({"path": 7, "mode": "c", "count": 9, "flag": "yes", "tags": ["a", 2, "c"],
                            "nested": {}, "opt": 3}),
        );
        let all = e.join("\n");
        assert!(
            all.contains("/path: expected \"string\", got integer"),
            "{all}"
        );
        assert!(all.contains("/mode: must be one of"), "{all}");
        assert!(all.contains("/count: must be <= 5"), "{all}");
        assert!(all.contains("/flag: expected \"boolean\""), "{all}");
        assert!(all.contains("/tags: allows at most 2 items"), "{all}");
        assert!(all.contains("/tags/1: expected \"string\""), "{all}");
        assert!(
            all.contains("/nested: missing required property \"x\""),
            "{all}"
        );
        assert!(
            all.contains("/opt: expected [\"string\",\"null\"]"),
            "{all}"
        );
    }

    #[test]
    fn rejects_fractional_integers_and_short_strings() {
        assert!(errs(json!({"path": "a", "count": 1.5}))[0].contains("got number"));
        assert!(errs(json!({"path": ""}))[0].contains("at least 1 characters"));
        assert!(errs(json!({"path": "12345678901"}))[0].contains("at most 10 characters"));
        assert!(errs(json!({"path": "a", "count": 0}))[0].contains(">= 1"));
    }

    #[test]
    fn check_schema_rejects_unsupported_keywords() {
        assert!(check_schema(&schema()).is_ok());
        assert!(check_schema(&json!({"type": "string"})).is_err());
        let e = check_schema(
            &json!({"type": "object", "properties": {"a": {"type": "string", "pattern": "^x"}}}),
        )
        .unwrap_err();
        assert!(e.contains("pattern"), "{e}");
        assert!(
            check_schema(&json!({"type": "object", "properties": {"a": {"type": "strng"}}}))
                .is_err()
        );
        assert!(check_schema(&json!({"type": "object", "oneOf": []})).is_err());
    }
}
