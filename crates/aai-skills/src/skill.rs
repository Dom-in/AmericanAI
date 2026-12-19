//! The Agent Skills `SKILL.md` model, parser and validator.
//!
//! Format facts implemented here were verified against the primary
//! specification (see the crate README for URLs and date). In short: a skill
//! is a directory with a `SKILL.md` made of YAML frontmatter and a Markdown
//! body; `name` and `description` are required; `license`, `compatibility`,
//! `metadata` and `allowed-tools` are optional.
//!
//! Two modes exist because the specification and the wild differ:
//! [`ParseMode::Strict`] is the specification as its reference validator
//! enforces it; [`ParseMode::Compatible`] accepts what real skill folders
//! contain (extra frontmatter keys, non-string metadata values, a YAML list
//! for `allowed-tools`, a directory named differently from the skill) and
//! reports each deviation as a warning instead of refusing the skill.

use crate::error::{SkillError, SkillResult};
use crate::inventory::{FileEntry, FileKind, SkillFile, inventory, skill_files};
use crate::limits::Limits;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value as Yaml;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

mod fields;
mod names;
pub use fields::split_tools;
use fields::*;
pub use names::name_problems;
use names::*;

mod folder;
pub use folder::read_skill_dir;
pub(crate) use folder::{files_of, parse_skill_in};

/// File name of the skill definition.
pub const SKILL_FILE: &str = "SKILL.md";
/// Spec: `name` is 1-64 characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Spec: `description` is 1-1024 characters.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
/// Spec: `compatibility` is 1-500 characters when present.
pub const MAX_COMPATIBILITY_CHARS: usize = 500;
/// Spec recommendation: keep `SKILL.md` under 500 lines.
pub const RECOMMENDED_MAX_LINES: usize = 500;
/// Frontmatter keys the specification defines.
pub const SPEC_FIELDS: [&str; 6] = [
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
    "allowed-tools",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParseMode {
    /// The specification exactly; every deviation is an error.
    Strict,
    /// Accept common real-world deviations and report them as warnings.
    Compatible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticLevel {
    Error,
    Warning,
}

/// One validation message, pointing at a line of `SKILL.md` when one can be determined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub level: DiagnosticLevel,
    /// 1-based line in `SKILL.md`.
    pub line: Option<usize>,
    pub field: Option<String>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        if let Some(field) = &self.field {
            write!(f, "field `{field}`: ")?;
        }
        f.write_str(&self.message)
    }
}

/// Frontmatter of a skill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillMeta {
    pub name: String,
    pub description: String,
    pub license: Option<String>,
    pub compatibility: Option<String>,
    /// String-to-string map; the place for client-specific properties.
    pub metadata: BTreeMap<String, String>,
    /// Tools the skill would like pre-approved, e.g. `Bash(git:*)`. The
    /// specification marks this experimental; here it is only ever a
    /// *request*, capped by what the user granted the package.
    pub allowed_tools: Vec<String>,
    /// Frontmatter keys outside the specification, kept for round-tripping
    /// (Compatible mode only; Strict rejects them).
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// A parsed `SKILL.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedSkill {
    pub meta: SkillMeta,
    /// The Markdown instructions after the frontmatter.
    pub body: String,
    /// 1-based line of `SKILL.md` on which the body starts.
    pub body_start_line: usize,
    pub warnings: Vec<Diagnostic>,
}

/// A skill directory read from disk: its definition and bundled files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillFolder {
    pub skill: ParsedSkill,
    /// Every file in the directory including `SKILL.md`, relative to it.
    pub files: Vec<SkillFile>,
}

struct Collector {
    mode: ParseMode,
    errors: Vec<Diagnostic>,
    warnings: Vec<Diagnostic>,
}

impl Collector {
    fn error(&mut self, line: Option<usize>, field: Option<&str>, message: impl Into<String>) {
        self.errors.push(Diagnostic {
            level: DiagnosticLevel::Error,
            line,
            field: field.map(str::to_string),
            message: message.into(),
        });
    }

    fn warn(&mut self, line: Option<usize>, field: Option<&str>, message: impl Into<String>) {
        self.warnings.push(Diagnostic {
            level: DiagnosticLevel::Warning,
            line,
            field: field.map(str::to_string),
            message: message.into(),
        });
    }

    /// A deviation the specification forbids but real skills contain.
    fn deviation(&mut self, line: Option<usize>, field: Option<&str>, message: impl Into<String>) {
        match self.mode {
            ParseMode::Strict => self.error(line, field, message),
            ParseMode::Compatible => self.warn(line, field, message),
        }
    }
}

/// Parse and validate the text of a `SKILL.md`.
///
/// `dir_name` is the name of the directory the file sits in, when known; the
/// specification requires it to equal `name`. On failure every problem found
/// is returned, not just the first.
pub fn parse_skill_md(
    text: &str,
    mode: ParseMode,
    dir_name: Option<&str>,
) -> Result<ParsedSkill, Vec<Diagnostic>> {
    let mut c = Collector {
        mode,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    if lines.first().map(|l| l.trim_end()) != Some("---") {
        c.error(
            Some(1),
            None,
            "SKILL.md must start with YAML frontmatter: the first line must be `---`",
        );
        return Err(c.errors);
    }
    let Some(close) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim_end() == "---")
        .map(|(i, _)| i)
    else {
        c.error(
            Some(1),
            None,
            "the frontmatter opened on line 1 is never closed: add a line containing only `---`",
        );
        return Err(c.errors);
    };
    let front_lines = &lines[1..close];
    let front = front_lines.join("\n");
    // Skip blank lines between the frontmatter and the first line of instructions.
    let mut body_start = close + 1;
    while body_start < lines.len() && lines[body_start].trim().is_empty() {
        body_start += 1;
    }
    let body = lines.get(body_start..).unwrap_or_default().join("\n");
    let body = body.trim_end().to_string();

    // A frontmatter line `key: ...` sits at file line index + 2 (1-based, after the opening `---`).
    let line_of = |key: &str| -> Option<usize> {
        front_lines
            .iter()
            .position(|l| {
                let l = l.trim_end();
                [key.to_string(), format!("\"{key}\""), format!("'{key}'")]
                    .iter()
                    .any(|k| {
                        l.strip_prefix(k.as_str())
                            .is_some_and(|rest| rest.trim_start().starts_with(':'))
                    })
            })
            .map(|i| i + 2)
    };

    let yaml: Yaml = match serde_yaml_ng::from_str(&front) {
        Ok(v) => v,
        Err(e) => {
            // Skills written for other clients often contain an unquoted colon; the
            // specification's implementation guide recommends retrying with the value quoted.
            let retried = (mode == ParseMode::Compatible)
                .then(|| quote_plain_values(front_lines))
                .flatten()
                .and_then(|(text, keys)| {
                    serde_yaml_ng::from_str::<Yaml>(&text)
                        .ok()
                        .map(|v| (v, keys))
                });
            match retried {
                Some((v, keys)) => {
                    for key in keys {
                        c.warn(
                            line_of(&key),
                            Some(&key),
                            "the value contains an unquoted `: ` or ` #`, which is not valid YAML; it was read as plain text. Quote it",
                        );
                    }
                    v
                }
                None => {
                    let line = e.location().map(|l| l.line() + 1);
                    c.error(line, None, format!("frontmatter is not valid YAML: {e}"));
                    return Err(c.errors);
                }
            }
        }
    };
    let map = match yaml {
        Yaml::Mapping(m) => m,
        Yaml::Null => {
            c.error(
                Some(2),
                None,
                "frontmatter is empty: `name` and `description` are required",
            );
            return Err(c.errors);
        }
        _ => {
            c.error(
                Some(2),
                None,
                "frontmatter must be a YAML mapping of `key: value` pairs",
            );
            return Err(c.errors);
        }
    };

    let mut name = None;
    let mut description = None;
    let mut license = None;
    let mut compatibility = None;
    let mut metadata = BTreeMap::new();
    let mut allowed_tools = Vec::new();
    let mut extra = BTreeMap::new();

    for (key, value) in &map {
        let Yaml::String(key) = key else {
            c.error(
                None,
                None,
                format!("frontmatter keys must be strings, found {}", describe(key)),
            );
            continue;
        };
        let line = line_of(key);
        match key.as_str() {
            "name" => name = string_field(&mut c, line, "name", value, false),
            "description" => description = string_field(&mut c, line, "description", value, false),
            "license" => license = string_field(&mut c, line, "license", value, true),
            "compatibility" => {
                compatibility = string_field(&mut c, line, "compatibility", value, false)
            }
            "metadata" => metadata = metadata_field(&mut c, line, value),
            "allowed-tools" => allowed_tools = allowed_tools_field(&mut c, line, value),
            other => {
                c.deviation(
                    line,
                    Some(other),
                    format!(
                        "unexpected frontmatter field; the specification only defines {}",
                        SPEC_FIELDS.join(", ")
                    ),
                );
                extra.insert(other.to_string(), yaml_to_json(value));
            }
        }
    }

    match &name {
        Some(n) => validate_name(&mut c, line_of("name"), n, dir_name),
        None if !map.contains_key("name") => {
            c.error(Some(2), Some("name"), "missing required field")
        }
        None => {}
    }
    match &description {
        Some(d) => {
            let chars = d.chars().count();
            if d.trim().is_empty() {
                c.error(
                    line_of("description"),
                    Some("description"),
                    "must not be empty",
                );
            } else if chars > MAX_DESCRIPTION_CHARS {
                c.error(
                    line_of("description"),
                    Some("description"),
                    format!("is {chars} characters; the limit is {MAX_DESCRIPTION_CHARS}"),
                );
            }
        }
        None if !map.contains_key("description") => {
            c.error(Some(2), Some("description"), "missing required field")
        }
        None => {}
    }
    if let Some(comp) = &compatibility {
        let chars = comp.chars().count();
        if comp.trim().is_empty() {
            c.error(
                line_of("compatibility"),
                Some("compatibility"),
                "must not be empty when present",
            );
        } else if chars > MAX_COMPATIBILITY_CHARS {
            c.error(
                line_of("compatibility"),
                Some("compatibility"),
                format!("is {chars} characters; the limit is {MAX_COMPATIBILITY_CHARS}"),
            );
        }
    }

    if body.is_empty() {
        c.warn(
            Some(close + 2),
            None,
            "the skill has no instructions after the frontmatter",
        );
    }
    if lines.len() > RECOMMENDED_MAX_LINES {
        c.warn(
            None,
            None,
            format!(
                "SKILL.md is {} lines; the specification recommends under {RECOMMENDED_MAX_LINES}, with detail moved to referenced files",
                lines.len()
            ),
        );
    }

    if !c.errors.is_empty() {
        return Err(c.errors);
    }
    match (name, description) {
        (Some(name), Some(description)) => Ok(ParsedSkill {
            meta: SkillMeta {
                name,
                description,
                license,
                compatibility,
                metadata,
                allowed_tools,
                extra,
            },
            body,
            body_start_line: body_start + 1,
            warnings: c.warnings,
        }),
        // Not reachable: a missing or mistyped required field always records an error above.
        _ => Err(vec![Diagnostic {
            level: DiagnosticLevel::Error,
            line: Some(2),
            field: None,
            message: "`name` and `description` are required".into(),
        }]),
    }
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;
