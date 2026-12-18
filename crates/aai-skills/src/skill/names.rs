//! Skill name rules and the YAML repair for unquoted values.

use super::*;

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
pub(super) const MAX_TOLERATED_NAME_CHARS: usize = 200;

pub(super) fn validate_name(
    c: &mut Collector,
    line: Option<usize>,
    name: &str,
    dir_name: Option<&str>,
) {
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
pub(super) fn quote_plain_values(front_lines: &[&str]) -> Option<(String, Vec<String>)> {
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
