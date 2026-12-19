//! Squeezing an input schema to fit the byte cap.

use super::*;

/// How hard the schema is squeezed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    /// Annotations only: examples, comments, titles, long patterns, deep descriptions.
    Light,
    /// Also validation-only keywords (lengths, ranges, counts, patterns).
    Validation,
    /// Also defaults, formats and every description below the first level.
    Bare,
}

/// Never shown to a model.
pub(super) const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$id",
    "$comment",
    "$anchor",
    "$vocabulary",
    "examples",
    "example",
    "title",
    "deprecated",
    "readOnly",
    "writeOnly",
    "contentMediaType",
    "contentEncoding",
    "contentSchema",
];

/// Enforced by the server; the model can do without them when space is short.
pub(super) const VALIDATION_ONLY: &[&str] = &[
    "pattern",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minContains",
    "maxContains",
    "minProperties",
    "maxProperties",
    "dependentRequired",
    "propertyNames",
];

/// Keywords whose value is a map of name to subschema.
pub(super) const SCHEMA_MAPS: &[&str] = &[
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
];

/// Keywords whose value is one subschema.
pub(super) const SCHEMA_ONE: &[&str] = &[
    "items",
    "additionalProperties",
    "unevaluatedProperties",
    "additionalItems",
    "unevaluatedItems",
    "contains",
    "not",
    "if",
    "then",
    "else",
];

/// Keywords whose value is a list of subschemas.
pub(super) const SCHEMA_LIST: &[&str] = &["anyOf", "oneOf", "allOf", "prefixItems"];

pub(super) struct Squeeze<'a> {
    caps: &'a TokenCaps,
    level: Level,
    nodes: usize,
}

pub(super) fn key_ok(key: &str) -> bool {
    key.chars().count() <= MAX_KEY_CHARS
        && !key.chars().any(|c| c.is_control())
        && sanitize_line(key, MAX_KEY_CHARS) == key
}

impl Squeeze<'_> {
    fn schema(&mut self, value: &Value, depth: usize) -> Value {
        self.nodes += 1;
        let Value::Object(map) = value else {
            // `true`/`false` schemas, or junk: booleans pass, anything else accepts all.
            return match value {
                Value::Bool(b) => Value::Bool(*b),
                _ => Value::Object(Map::new()),
            };
        };
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return Value::Object(Map::new());
        }
        let mut out = Map::new();
        for (key, child) in map {
            if !key_ok(key) || key.starts_with("x-") || ANNOTATIONS.contains(&key.as_str()) {
                continue;
            }
            let k = key.as_str();
            if self.level >= Level::Validation && VALIDATION_ONLY.contains(&k) {
                continue;
            }
            if self.level >= Level::Bare && matches!(k, "default" | "format") {
                continue;
            }
            if k == "pattern"
                && child
                    .as_str()
                    .is_none_or(|p| p.chars().count() > self.caps.max_pattern_chars)
            {
                continue;
            }
            if k == "additionalProperties" && self.level >= Level::Validation && child.is_boolean()
            {
                continue;
            }
            if k == "description" {
                let max_depth = if self.level >= Level::Bare {
                    self.caps.nested_description_depth.min(1)
                } else {
                    self.caps.nested_description_depth
                };
                let limit = if self.level >= Level::Bare {
                    self.caps.schema_description_bytes.min(120)
                } else {
                    self.caps.schema_description_bytes
                };
                if depth <= max_depth
                    && let Some(text) = child.as_str()
                {
                    let text = compact_description(&sanitize_text(text, 4096), limit);
                    if !text.is_empty() {
                        out.insert(key.clone(), Value::String(text));
                    }
                }
                continue;
            }
            let kept = if SCHEMA_MAPS.contains(&k) {
                match child {
                    Value::Object(entries) => Value::Object(
                        entries
                            .iter()
                            .filter(|(name, _)| key_ok(name))
                            .map(|(name, sub)| (name.clone(), self.schema(sub, depth + 1)))
                            .collect(),
                    ),
                    _ => continue,
                }
            } else if SCHEMA_ONE.contains(&k) {
                match child {
                    // Old-style tuple `items: [..]`.
                    Value::Array(items) => {
                        Value::Array(items.iter().map(|s| self.schema(s, depth + 1)).collect())
                    }
                    other => self.schema(other, depth + 1),
                }
            } else if SCHEMA_LIST.contains(&k) {
                match child {
                    Value::Array(items) => {
                        Value::Array(items.iter().map(|s| self.schema(s, depth + 1)).collect())
                    }
                    _ => continue,
                }
            } else {
                // type, required, enum, const, $ref, default, format, ...: plain data.
                self.data(child, 0)
            };
            out.insert(key.clone(), kept);
        }
        Value::Object(out)
    }

    /// A non-schema value (enum members, defaults): strings sanitised, size bounded.
    fn data(&mut self, value: &Value, depth: usize) -> Value {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return Value::Null;
        }
        match value {
            Value::String(s) => Value::String(sanitize_result_text(s)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.data(v, depth + 1)).collect())
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(k, _)| key_ok(k))
                    .map(|(k, v)| (k.clone(), self.data(v, depth + 1)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

/// An input schema as shown to a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSchema {
    pub schema: Value,
    /// Even the barest form exceeded the cap; `schema` is an open object.
    pub too_large: bool,
}

/// The input schema squeezed to fit `caps.schema_bytes`.
pub fn compact_schema(schema: &Value, caps: &TokenCaps) -> ModelSchema {
    for level in [Level::Light, Level::Validation, Level::Bare] {
        let mut squeeze = Squeeze {
            caps,
            level,
            nodes: 0,
        };
        let mut out = match squeeze.schema(schema, 0) {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        out.insert("type".into(), json!("object"));
        let out = Value::Object(out);
        if out.to_string().len() <= caps.schema_bytes {
            return ModelSchema {
                schema: out,
                too_large: false,
            };
        }
    }
    ModelSchema {
        schema: json!({"type": "object"}),
        too_large: true,
    }
}
