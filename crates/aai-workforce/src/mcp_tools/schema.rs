//! The registry's copy of an MCP tool's input schema.

use serde_json::{Map, Value, json};

/// The registry's copy of an MCP input schema: only the keywords the
/// registry's validator understands are kept (it refuses schemas with any
/// other), so constraints such as `pattern`, `format` or `anyOf` are not
/// checked by the registry. The server still receives the arguments as
/// given and remains responsible for validating them.
pub fn registry_schema(schema: &Value) -> Value {
    let mut out = match registry_node(schema, 0) {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    out.insert("type".into(), json!("object"));
    if !out.get("properties").is_some_and(Value::is_object) {
        out.remove("properties");
    }
    Value::Object(out)
}

fn registry_node(schema: &Value, depth: usize) -> Value {
    const TYPES: &[&str] = &[
        "object", "array", "string", "integer", "number", "boolean", "null",
    ];
    let Some(obj) = schema.as_object() else {
        return json!({});
    };
    if depth > 16 {
        return json!({});
    }
    let mut out = Map::new();
    for (key, value) in obj {
        let keep = match key.as_str() {
            "type" => match value {
                Value::String(t) => TYPES.contains(&t.as_str()),
                Value::Array(ts) => {
                    !ts.is_empty()
                        && ts
                            .iter()
                            .all(|t| t.as_str().is_some_and(|t| TYPES.contains(&t)))
                }
                _ => false,
            },
            "required" => value
                .as_array()
                .is_some_and(|r| r.iter().all(Value::is_string)),
            "properties" => {
                if let Some(props) = value.as_object() {
                    let cleaned: Map<String, Value> = props
                        .iter()
                        .map(|(name, sub)| (name.clone(), registry_node(sub, depth + 1)))
                        .collect();
                    out.insert(key.clone(), Value::Object(cleaned));
                }
                false
            }
            "items" => {
                if value.is_object() {
                    out.insert(key.clone(), registry_node(value, depth + 1));
                }
                false
            }
            "additionalProperties" => value.is_boolean(),
            "enum" => value.as_array().is_some_and(|a| !a.is_empty()),
            "minimum" | "maximum" => value.is_number(),
            "minLength" | "maxLength" | "minItems" | "maxItems" => value.is_u64(),
            "description" | "title" => value.is_string(),
            "default" => true,
            _ => false,
        };
        if keep {
            out.insert(key.clone(), value.clone());
        }
    }
    Value::Object(out)
}
