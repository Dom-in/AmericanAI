//! HTTP header mirroring required by revision 2026-07-28.
//!
//! Selected body fields are repeated as headers (`Mcp-Method`, `Mcp-Name`,
//! `Mcp-Param-*`) so intermediaries can route without parsing JSON. Servers
//! reject requests whose headers and body disagree, so the client must
//! produce them exactly as specified.

use base64::Engine;
use serde_json::Value;

/// True for bytes allowed in an HTTP field-name token (RFC 9110 `tchar`).
fn is_tchar(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// Encode a value for a header: as-is when it is plain visible ASCII, else
/// `=?base64?<base64 of UTF-8>?=`. A plain value that looks like the sentinel
/// is encoded too, so the two forms cannot be confused.
pub fn encode_header_value(value: &str) -> String {
    let plain = value.bytes().all(|b| (0x20..=0x7E).contains(&b))
        && !value.starts_with(' ')
        && !value.ends_with(' ')
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if plain {
        value.to_string()
    } else {
        format!(
            "=?base64?{}?=",
            base64::engine::general_purpose::STANDARD.encode(value.as_bytes())
        )
    }
}

/// Collect the `x-mcp-header` annotations of an input schema as
/// `(header name suffix, property path)`.
///
/// `Err` means the tool definition violates the specification's constraints,
/// in which case a client on the HTTP transport must not offer the tool.
pub fn param_headers(input_schema: &Value) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut found = Vec::new();
    collect(input_schema, &mut Vec::new(), true, &mut found, 0)?;
    for (i, (name, _)) in found.iter().enumerate() {
        if found[..i]
            .iter()
            .any(|(other, _)| other.eq_ignore_ascii_case(name))
        {
            return Err(format!("x-mcp-header {name:?} is used more than once"));
        }
    }
    Ok(found)
}

fn collect(
    schema: &Value,
    path: &mut Vec<String>,
    reachable: bool,
    found: &mut Vec<(String, Vec<String>)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 64 {
        return Ok(());
    }
    let Value::Object(map) = schema else {
        return Ok(());
    };
    if let Some(annotation) = map.get("x-mcp-header") {
        let name = annotation.as_str().ok_or("x-mcp-header must be a string")?;
        if name.is_empty() || !name.chars().all(is_tchar) {
            return Err(format!(
                "x-mcp-header {name:?} is not a valid header name token"
            ));
        }
        if !reachable || path.is_empty() {
            return Err(format!(
                "x-mcp-header {name:?} is not on a statically reachable property"
            ));
        }
        match map.get("type").and_then(Value::as_str) {
            Some("string" | "integer" | "boolean") => {}
            other => {
                return Err(format!(
                    "x-mcp-header {name:?} is on a parameter of type {other:?}"
                ));
            }
        }
        found.push((name.to_string(), path.clone()));
    }
    for (key, child) in map {
        match (key.as_str(), child) {
            ("properties", Value::Object(properties)) => {
                for (property, subschema) in properties {
                    path.push(property.clone());
                    collect(subschema, path, reachable, found, depth + 1)?;
                    path.pop();
                }
            }
            ("x-mcp-header", _) => {}
            // Anything reached through arrays, composition, conditionals or references is not statically reachable.
            (_, Value::Object(_)) => collect(child, path, false, found, depth + 1)?,
            (_, Value::Array(items)) => {
                for item in items {
                    collect(item, path, false, found, depth + 1)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The `Mcp-Param-*` headers for one call: `(full header name, encoded value)`.
/// Absent and null arguments produce no header.
pub fn param_header_values(
    input_schema: &Value,
    arguments: &Value,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (name, path) in param_headers(input_schema)? {
        let mut cursor = arguments;
        let mut present = true;
        for step in &path {
            match cursor.get(step) {
                Some(next) => cursor = next,
                None => {
                    present = false;
                    break;
                }
            }
        }
        if !present {
            continue;
        }
        let text = match cursor {
            Value::Null => continue,
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
            other => {
                return Err(format!(
                    "argument for header {name:?} is not a string, integer or boolean: {other}"
                ));
            }
        };
        out.push((format!("Mcp-Param-{name}"), encode_header_value(&text)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_follow_the_specification_examples() {
        assert_eq!(encode_header_value("us-west1"), "us-west1");
        assert_eq!(
            encode_header_value("Hello, 世界"),
            "=?base64?SGVsbG8sIOS4lueVjA==?="
        );
        assert_eq!(encode_header_value(" padded "), "=?base64?IHBhZGRlZCA=?=");
        assert_eq!(
            encode_header_value("line1\nline2"),
            "=?base64?bGluZTEKbGluZTI=?="
        );
        assert_eq!(
            encode_header_value("=?base64?literal?="),
            "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="
        );
    }

    #[test]
    fn annotated_parameters_become_headers() {
        let schema = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "opts": {"type": "object", "properties": {"dry": {"type": "boolean", "x-mcp-header": "Dry-Run"}}},
            "query": {"type": "string"}
        }});
        let headers = param_header_values(
            &schema,
            &json!({"region": "us-west1", "opts": {"dry": true}, "query": "q"}),
        )
        .unwrap();
        assert!(headers.contains(&("Mcp-Param-Region".into(), "us-west1".into())));
        assert!(headers.contains(&("Mcp-Param-Dry-Run".into(), "true".into())));
        // Missing and null arguments are omitted.
        assert!(
            param_header_values(&schema, &json!({"region": null}))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn invalid_annotations_reject_the_tool() {
        let bad = [
            json!({"properties": {"a": {"type": "number", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad Name"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "X"}, "b": {"type": "string", "x-mcp-header": "x"}}}),
            json!({"properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "X"}}}}),
            json!({"anyOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "X"}}}]}),
        ];
        for schema in bad {
            assert!(param_headers(&schema).is_err(), "{schema}");
        }
        assert!(
            param_headers(&json!({"properties": {"a": {"type": "string"}}}))
                .unwrap()
                .is_empty()
        );
    }
}
