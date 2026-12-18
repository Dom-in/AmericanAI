//! Frontmatter field readers: YAML values to typed skill metadata.

use super::*;

pub(super) fn describe(v: &Yaml) -> &'static str {
    match v {
        Yaml::Null => "null",
        Yaml::Bool(_) => "a boolean",
        Yaml::Number(_) => "a number",
        Yaml::String(_) => "a string",
        Yaml::Sequence(_) => "a list",
        Yaml::Mapping(_) => "a mapping",
        Yaml::Tagged(_) => "a tagged value",
    }
}

pub(super) fn scalar_text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::Bool(b) => Some(b.to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::String(s) => Some(s.clone()),
        _ => None,
    }
}

pub(super) fn yaml_to_json(v: &Yaml) -> serde_json::Value {
    // Mappings with non-string keys and tagged values have no JSON form; keep a readable rendering.
    serde_json::to_value(v).unwrap_or_else(|_| serde_json::Value::String(format!("{v:?}")))
}

pub(super) fn string_field(
    c: &mut Collector,
    line: Option<usize>,
    field: &str,
    value: &Yaml,
    lenient_scalar: bool,
) -> Option<String> {
    match value {
        Yaml::String(s) => Some(s.trim().to_string()),
        Yaml::Bool(_) | Yaml::Number(_) if lenient_scalar && c.mode == ParseMode::Compatible => {
            c.warn(
                line,
                Some(field),
                format!(
                    "should be a string, found {}; quote the value",
                    describe(value)
                ),
            );
            scalar_text(value)
        }
        other => {
            c.error(
                line,
                Some(field),
                format!("must be a string, found {}", describe(other)),
            );
            None
        }
    }
}

pub(super) fn metadata_field(
    c: &mut Collector,
    line: Option<usize>,
    value: &Yaml,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Yaml::Mapping(map) = value else {
        c.error(
            line,
            Some("metadata"),
            format!(
                "must be a mapping of string keys to string values, found {}",
                describe(value)
            ),
        );
        return out;
    };
    for (k, v) in map {
        let Some(key) = scalar_text(k) else {
            c.error(
                line,
                Some("metadata"),
                format!("keys must be strings, found {}", describe(k)),
            );
            continue;
        };
        match v {
            Yaml::String(s) => {
                out.insert(key, s.clone());
            }
            Yaml::Bool(_) | Yaml::Number(_) => {
                c.deviation(
                    line,
                    Some("metadata"),
                    format!(
                        "value of `{key}` must be a string, found {}; quote it",
                        describe(v)
                    ),
                );
                if let Some(text) = scalar_text(v) {
                    out.insert(key, text);
                }
            }
            other => {
                c.deviation(
                    line,
                    Some("metadata"),
                    format!(
                        "value of `{key}` must be a string, found {}",
                        describe(other)
                    ),
                );
                out.insert(key, yaml_to_json(other).to_string());
            }
        }
    }
    out
}

pub(super) fn allowed_tools_field(
    c: &mut Collector,
    line: Option<usize>,
    value: &Yaml,
) -> Vec<String> {
    match value {
        Yaml::String(s) => split_tools(s),
        Yaml::Null => Vec::new(),
        Yaml::Sequence(items) => {
            c.deviation(
                line,
                Some("allowed-tools"),
                "must be a space-separated string, found a list",
            );
            let mut out = Vec::new();
            for item in items {
                match item {
                    // A list item is one tool, even when it contains spaces.
                    Yaml::String(s) if !s.trim().is_empty() => out.push(s.trim().to_string()),
                    Yaml::String(_) => {}
                    other => c.error(
                        line,
                        Some("allowed-tools"),
                        format!("list items must be strings, found {}", describe(other)),
                    ),
                }
            }
            dedup(out)
        }
        other => {
            c.error(
                line,
                Some("allowed-tools"),
                format!(
                    "must be a space-separated string, found {}",
                    describe(other)
                ),
            );
            Vec::new()
        }
    }
}

/// Split an `allowed-tools` string into tool tokens.
///
/// The specification says "space-separated", but its own example contains
/// patterns such as `Bash(git:*)` and real skills write `Bash(git add:*)`, so
/// whitespace inside parentheses does not split. Commas outside parentheses
/// are accepted as separators too.
pub fn split_tools(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            c if depth == 0 && (c.is_whitespace() || c == ',') => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    dedup(out)
}

pub(super) fn dedup(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|i| seen.insert(i.clone()))
        .collect()
}
