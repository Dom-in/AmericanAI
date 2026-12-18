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

fn describe(v: &Yaml) -> &'static str {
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

fn scalar_text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::Bool(b) => Some(b.to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn yaml_to_json(v: &Yaml) -> serde_json::Value {
    // Mappings with non-string keys and tagged values have no JSON form; keep a readable rendering.
    serde_json::to_value(v).unwrap_or_else(|_| serde_json::Value::String(format!("{v:?}")))
}

fn string_field(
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

fn metadata_field(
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

fn allowed_tools_field(c: &mut Collector, line: Option<usize>, value: &Yaml) -> Vec<String> {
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

fn dedup(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|i| seen.insert(i.clone()))
        .collect()
}

/// Check a skill name against the specification's naming rules.
///
/// Returns the list of violated rules (empty when valid). Following the
/// reference validator, "letters and digits" means Unicode alphanumerics that
/// are not uppercase, so names in other scripts are accepted; unlike it, no
/// NFKC normalisation is applied — the name is compared as written.
pub fn name_problems(name: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let chars = name.chars().count();
    if chars == 0 {
        problems.push("must not be empty".to_string());
        return problems;
    }
    if chars > MAX_NAME_CHARS {
        problems.push(format!(
            "is {chars} characters; the limit is {MAX_NAME_CHARS}"
        ));
    }
    if name.chars().any(char::is_uppercase) {
        problems.push("must be lowercase".to_string());
    }
    if name.starts_with('-') || name.ends_with('-') {
        problems.push("must not start or end with a hyphen".to_string());
    }
    if name.contains("--") {
        problems.push("must not contain consecutive hyphens".to_string());
    }
    if let Some(bad) = name.chars().find(|c| !(c.is_alphanumeric() || *c == '-')) {
        problems.push(format!(
            "contains {bad:?}; only lowercase letters, digits and hyphens are allowed"
        ));
    }
    problems
}

/// Longest name tolerated in Compatible mode (the specification's limit is 64).
const MAX_TOLERATED_NAME_CHARS: usize = 200;

fn validate_name(c: &mut Collector, line: Option<usize>, name: &str, dir_name: Option<&str>) {
    // Whatever the mode, a name must be safe to show on one line and to use as a directory name.
    let unusable = name.is_empty()
        || name.chars().count() > MAX_TOLERATED_NAME_CHARS
        || !matches!(crate::paths::normalize_relative(name), Ok(n) if n == name && !n.contains('/'));
    if unusable && c.mode == ParseMode::Compatible {
        let why = name_problems(name).join("; ");
        c.error(
            line,
            Some("name"),
            format!("cannot be used as a skill name ({why})"),
        );
        return;
    }
    // The specification's naming rules. Its implementation guide asks clients to warn and
    // load anyway when a skill written for another client breaks them.
    for problem in name_problems(name) {
        c.deviation(line, Some("name"), problem);
    }
    if let Some(dir) = dir_name
        && dir != name
    {
        c.deviation(
            line,
            Some("name"),
            format!("`{name}` must match the skill's directory name `{dir}`"),
        );
    }
}

/// Repair the most common YAML mistake in skills written for other clients:
/// an unquoted single-line value that contains `: ` (for example
/// `description: Use this skill when: the user asks about PDFs`). Returns the
/// repaired frontmatter and the keys that were quoted, or `None` if nothing
/// could be repaired. Only top-level specification string fields are touched.
fn quote_plain_values(front_lines: &[&str]) -> Option<(String, Vec<String>)> {
    let mut repaired = Vec::new();
    let mut out = Vec::with_capacity(front_lines.len());
    for line in front_lines {
        let fixed = [
            "name",
            "description",
            "license",
            "compatibility",
            "allowed-tools",
        ]
        .iter()
        .find_map(|key| {
            let value = line.strip_prefix(key)?.strip_prefix(':')?.trim();
            let plain = !value.is_empty()
                && !value.starts_with([
                    '"', '\'', '|', '>', '[', '{', '&', '*', '!', '#', '%', '@', '`',
                ]);
            (plain && (value.contains(": ") || value.ends_with(':') || value.contains(" #"))).then(
                || {
                    repaired.push(key.to_string());
                    format!(
                        "{key}: \"{}\"",
                        value.replace('\\', "\\\\").replace('"', "\\\"")
                    )
                },
            )
        });
        out.push(fixed.unwrap_or_else(|| line.to_string()));
    }
    (!repaired.is_empty()).then(|| (out.join("\n"), repaired))
}

/// Read a skill directory: locate and parse `SKILL.md`, and inventory the bundled files.
pub fn read_skill_dir(dir: &Path, mode: ParseMode, limits: &Limits) -> SkillResult<SkillFolder> {
    let files = inventory(dir, limits)?;
    let dir_name = dir.file_name().and_then(|n| n.to_str());
    let skill = parse_skill_in(dir, "", &files, mode, dir_name, limits)?;
    Ok(SkillFolder {
        skill,
        files: files_of(&files, ""),
    })
}

fn invalid(path: &str, message: String) -> SkillError {
    SkillError::InvalidSkill {
        path: path.to_string(),
        diagnostics: vec![Diagnostic {
            level: DiagnosticLevel::Error,
            line: None,
            field: None,
            message,
        }],
    }
}

/// Parse the `SKILL.md` of the skill at `rel_dir` (forward slashes, `""` for
/// the root) inside an already inventoried tree rooted at `root`.
pub(crate) fn parse_skill_in(
    root: &Path,
    rel_dir: &str,
    files: &[FileEntry],
    mode: ParseMode,
    dir_name: Option<&str>,
    limits: &Limits,
) -> SkillResult<ParsedSkill> {
    let prefix = if rel_dir.is_empty() {
        String::new()
    } else {
        format!("{rel_dir}/")
    };
    let shown = format!("{prefix}{SKILL_FILE}");
    // Names of files directly inside the skill directory.
    let direct = |f: &FileEntry| {
        f.path
            .strip_prefix(&prefix)
            .filter(|rest| !rest.contains('/'))
            .map(str::to_string)
    };
    let exact = files
        .iter()
        .find(|f| direct(f).as_deref() == Some(SKILL_FILE));
    // Some tools write `skill.md`; accept it outside Strict mode.
    let loose = files
        .iter()
        .find(|f| direct(f).is_some_and(|n| n.eq_ignore_ascii_case(SKILL_FILE)));
    let (found, misnamed) = match (exact, loose, mode) {
        (Some(f), _, _) => (f, None),
        (None, Some(f), ParseMode::Compatible) => (f, direct(f)),
        _ => return Err(invalid(&shown, "missing required file SKILL.md".into())),
    };
    let bytes = crate::paths::read_within(root, &found.path, limits.max_skill_md_bytes)?;
    let text = String::from_utf8(bytes).map_err(|e| {
        invalid(
            &shown,
            format!(
                "SKILL.md is not valid UTF-8 (first invalid byte at offset {})",
                e.utf8_error().valid_up_to()
            ),
        )
    })?;
    let mut parsed =
        parse_skill_md(&text, mode, dir_name).map_err(|diagnostics| SkillError::InvalidSkill {
            path: shown,
            diagnostics,
        })?;
    if let Some(actual) = misnamed {
        parsed.warnings.push(Diagnostic {
            level: DiagnosticLevel::Warning,
            line: None,
            field: None,
            message: format!(
                "the definition file is named `{actual}`; the specification requires `SKILL.md`"
            ),
        });
    }
    Ok(parsed)
}

/// The files of the skill at `rel_dir` within a package inventory.
pub(crate) fn files_of(files: &[FileEntry], rel_dir: &str) -> Vec<SkillFile> {
    if rel_dir.is_empty() {
        files
            .iter()
            .map(|f| SkillFile {
                path: f.path.clone(),
                size: f.size,
                sha256: f.sha256.clone(),
                kind: FileKind::of(&f.path),
            })
            .collect()
    } else {
        skill_files(files, rel_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "---\nname: pdf-processing\ndescription: Extract PDF text, fill forms, merge files. Use when handling PDFs.\nlicense: Apache-2.0\ncompatibility: Requires Python 3.14+ and uv\nmetadata:\n  author: example-org\n  version: \"1.0\"\nallowed-tools: Bash(git:*) Bash(jq:*) Read\n---\n\n# PDF processing\n\nStep one.\n";

    fn errors(text: &str, mode: ParseMode, dir: Option<&str>) -> Vec<Diagnostic> {
        parse_skill_md(text, mode, dir).expect_err("expected the skill to be rejected")
    }

    #[test]
    fn parses_the_specification_example_in_strict_mode() {
        let s = parse_skill_md(VALID, ParseMode::Strict, Some("pdf-processing")).unwrap();
        assert_eq!(s.meta.name, "pdf-processing");
        assert!(s.meta.description.starts_with("Extract PDF text"));
        assert_eq!(s.meta.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(
            s.meta.compatibility.as_deref(),
            Some("Requires Python 3.14+ and uv")
        );
        assert_eq!(s.meta.metadata["author"], "example-org");
        assert_eq!(s.meta.metadata["version"], "1.0");
        assert_eq!(s.meta.allowed_tools, ["Bash(git:*)", "Bash(jq:*)", "Read"]);
        assert_eq!(s.body, "# PDF processing\n\nStep one.");
        assert_eq!(s.body_start_line, 12);
        assert!(s.warnings.is_empty());
    }

    #[test]
    fn minimal_skill_with_crlf_and_bom() {
        let text = "\u{feff}---\r\nname: a\r\ndescription: Does a thing.\r\n---\r\nBody\r\n";
        let s = parse_skill_md(text, ParseMode::Strict, Some("a")).unwrap();
        assert_eq!(s.meta.name, "a");
        assert_eq!(s.body, "Body");
    }

    #[test]
    fn block_scalar_descriptions_are_supported() {
        let text =
            "---\nname: notes\ndescription: >\n  Folded text\n  over two lines.\n---\nBody\n";
        let s = parse_skill_md(text, ParseMode::Strict, None).unwrap();
        assert_eq!(s.meta.description, "Folded text over two lines.");
    }

    #[test]
    fn missing_frontmatter_and_unclosed_frontmatter() {
        let e = errors("# Just markdown\n", ParseMode::Compatible, None);
        assert_eq!(e[0].line, Some(1));
        assert!(e[0].message.contains("first line must be `---`"));
        let e = errors(
            "---\nname: a\ndescription: b\n",
            ParseMode::Compatible,
            None,
        );
        assert!(e[0].message.contains("never closed"));
    }

    #[test]
    fn invalid_yaml_reports_the_file_line() {
        let text = "---\nname: a\ndescription: b\nmetadata:\n  key: [unclosed\n---\nBody\n";
        let e = errors(text, ParseMode::Compatible, None);
        assert!(e[0].message.contains("not valid YAML"), "{}", e[0]);
        let line = e[0].line.expect("YAML errors carry a line");
        assert!((5..=6).contains(&line), "line {line}");
    }

    #[test]
    fn missing_required_fields_are_all_reported() {
        let e = errors(
            "---\nlicense: MIT\n---\nBody\n",
            ParseMode::Compatible,
            None,
        );
        let fields: Vec<_> = e.iter().filter_map(|d| d.field.as_deref()).collect();
        assert_eq!(fields, ["name", "description"]);
        assert!(e.iter().all(|d| d.message == "missing required field"));
    }

    #[test]
    fn name_rules_with_line_numbers() {
        let cases = [
            ("PDF-Processing", "must be lowercase"),
            ("-pdf", "must not start or end with a hyphen"),
            ("pdf-", "must not start or end with a hyphen"),
            ("pdf--processing", "consecutive hyphens"),
            (
                "pdf_processing",
                "only lowercase letters, digits and hyphens",
            ),
            (
                "pdf processing",
                "only lowercase letters, digits and hyphens",
            ),
        ];
        for (name, want) in cases {
            let text = format!("---\ndescription: d\nname: \"{name}\"\n---\nBody\n");
            let e = errors(&text, ParseMode::Strict, None);
            assert!(e.iter().any(|d| d.message.contains(want)), "{name}: {e:?}");
            assert!(
                e.iter()
                    .all(|d| d.line == Some(3) && d.field.as_deref() == Some("name")),
                "{name}: {e:?}"
            );
        }
        let long = "a".repeat(65);
        let long_text = format!("---\nname: {long}\ndescription: d\n---\nB\n");
        let e = errors(&long_text, ParseMode::Strict, None);
        assert!(e[0].message.contains("65 characters; the limit is 64"));
        // Compatible mode loads such skills and reports the deviation instead.
        let tolerated = parse_skill_md(&long_text, ParseMode::Compatible, None).unwrap();
        assert!(tolerated.warnings[0].message.contains("65 characters"));
        let tolerated = parse_skill_md(
            "---\nname: PDF_Tools\ndescription: d\n---\nB\n",
            ParseMode::Compatible,
            None,
        )
        .unwrap();
        assert_eq!(tolerated.meta.name, "PDF_Tools");
        assert_eq!(tolerated.warnings.len(), 2, "{:?}", tolerated.warnings);
        // ...but never a name that is unsafe as a directory name or absurdly long.
        for bad in ["../evil", "a/b", "nul", "trailing.", "C:evil", ""] {
            let text = format!("---\nname: \"{bad}\"\ndescription: d\n---\nB\n");
            let e = errors(&text, ParseMode::Compatible, None);
            assert!(
                e[0].field.as_deref() == Some("name") && e[0].line == Some(2),
                "{bad}: {e:?}"
            );
        }
        let huge = format!("---\nname: {}\ndescription: d\n---\nB\n", "a".repeat(201));
        assert!(parse_skill_md(&huge, ParseMode::Compatible, None).is_err());
        let max = format!("---\nname: {}\ndescription: d\n---\nB\n", "a".repeat(64));
        assert!(parse_skill_md(&max, ParseMode::Strict, None).is_ok());
        // Non-ASCII lowercase letters are accepted, as by the reference validator.
        assert!(
            parse_skill_md(
                "---\nname: données-café\ndescription: d\n---\nB\n",
                ParseMode::Strict,
                None
            )
            .is_ok()
        );
    }

    #[test]
    fn length_limits_on_description_and_compatibility() {
        let text = format!("---\nname: a\ndescription: {}\n---\nB\n", "d".repeat(1025));
        let e = errors(&text, ParseMode::Compatible, None);
        assert_eq!(e[0].line, Some(3));
        assert!(e[0].message.contains("1025 characters; the limit is 1024"));
        let text = format!(
            "---\nname: a\ndescription: d\ncompatibility: {}\n---\nB\n",
            "c".repeat(501)
        );
        let e = errors(&text, ParseMode::Compatible, None);
        assert_eq!(
            (e[0].line, e[0].field.as_deref()),
            (Some(4), Some("compatibility"))
        );
        let e = errors(
            "---\nname: a\ndescription: \"\"\n---\nB\n",
            ParseMode::Compatible,
            None,
        );
        assert!(e[0].message.contains("must not be empty"));
    }

    #[test]
    fn wrong_types_are_errors() {
        let e = errors(
            "---\nname: 123\ndescription: [a, b]\n---\nB\n",
            ParseMode::Compatible,
            None,
        );
        assert!(e.iter().any(|d| d.field.as_deref() == Some("name")
            && d.message.contains("must be a string, found a number")));
        assert!(e.iter().any(
            |d| d.field.as_deref() == Some("description") && d.message.contains("found a list")
        ));
        let e = errors(
            "---\nname: a\ndescription: d\nmetadata: nope\n---\nB\n",
            ParseMode::Compatible,
            None,
        );
        assert!(e[0].message.contains("must be a mapping"));
    }

    #[test]
    fn strict_rejects_what_compatible_tolerates() {
        let text = "---\nname: my-skill\ndescription: d\nmetadata:\n  version: 2\nallowed-tools:\n  - Read\n  - Bash(git add:*)\nargument-hint: file\n---\nBody\n";
        let e = errors(text, ParseMode::Strict, Some("other-dir"));
        assert!(
            e.iter()
                .any(|d| d.field.as_deref() == Some("argument-hint") && d.line == Some(9))
        );
        assert!(e.iter().any(|d| d.field.as_deref() == Some("metadata")));
        assert!(
            e.iter()
                .any(|d| d.field.as_deref() == Some("allowed-tools"))
        );
        assert!(e.iter().any(|d| {
            d.message
                .contains("must match the skill's directory name `other-dir`")
        }));

        let s = parse_skill_md(text, ParseMode::Compatible, Some("other-dir")).unwrap();
        assert_eq!(s.meta.metadata["version"], "2");
        assert_eq!(s.meta.allowed_tools, ["Read", "Bash(git add:*)"]);
        assert_eq!(s.meta.extra["argument-hint"], "file");
        assert_eq!(s.warnings.len(), 4);
    }

    #[test]
    fn unquoted_colons_are_repaired_in_compatible_mode_only() {
        let text = "---\nname: pdf\ndescription: Use this skill when: the user asks about \"PDFs\"\n---\nB\n";
        let e = errors(text, ParseMode::Strict, None);
        assert!(e[0].message.contains("not valid YAML"));
        let s = parse_skill_md(text, ParseMode::Compatible, None).unwrap();
        assert_eq!(
            s.meta.description,
            "Use this skill when: the user asks about \"PDFs\""
        );
        assert_eq!(s.warnings.len(), 1);
        assert_eq!(
            (s.warnings[0].line, s.warnings[0].field.as_deref()),
            (Some(3), Some("description"))
        );
        // Anything the repair cannot fix is still an error.
        let broken = "---\nname: pdf\ndescription: when: x\nmetadata: [unclosed\n---\nB\n";
        assert!(parse_skill_md(broken, ParseMode::Compatible, None).is_err());
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let e = errors(
            "---\nname: a\nname: b\ndescription: d\n---\nB\n",
            ParseMode::Compatible,
            None,
        );
        assert!(e[0].message.contains("not valid YAML"));
    }

    #[test]
    fn tool_splitting_respects_parentheses() {
        assert_eq!(
            split_tools("Bash(git add:*)  Read,Write Read"),
            ["Bash(git add:*)", "Read", "Write"]
        );
        assert!(split_tools("   ").is_empty());
    }

    #[test]
    fn reads_a_standard_skill_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pdf-processing");
        std::fs::create_dir_all(root.join("references")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("SKILL.md"), VALID).unwrap();
        std::fs::write(root.join("references/REFERENCE.md"), "ref").unwrap();
        std::fs::write(root.join("scripts/extract.py"), "print(1)").unwrap();
        std::fs::write(root.join("assets/template.txt"), "t").unwrap();
        std::fs::write(root.join("LICENSE.txt"), "l").unwrap();
        let folder = read_skill_dir(&root, ParseMode::Strict, &Limits::default()).unwrap();
        assert_eq!(folder.skill.meta.name, "pdf-processing");
        let kinds: Vec<_> = folder
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.kind))
            .collect();
        use FileKind::*;
        assert_eq!(
            kinds,
            [
                ("LICENSE.txt", Other),
                ("SKILL.md", Instructions),
                ("assets/template.txt", Asset),
                ("references/REFERENCE.md", Reference),
                ("scripts/extract.py", Script)
            ]
        );
        assert_eq!(
            folder.files[1].sha256,
            crate::inventory::sha256_hex(VALID.as_bytes())
        );
    }

    #[test]
    fn missing_skill_md_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README.md"), "x").unwrap();
        let e = read_skill_dir(dir.path(), ParseMode::Compatible, &Limits::default()).unwrap_err();
        assert!(
            e.to_string().contains("missing required file SKILL.md"),
            "{e}"
        );
    }
}
