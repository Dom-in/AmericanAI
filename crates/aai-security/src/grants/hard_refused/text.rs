//! Text and path normalisation used to match calls against the list.

use super::*;

/// Whether the text builds strings by concatenation, so that names may be
/// split across pieces (`"security_"||"audit"`, `'Format'+'-Volume'`).
pub(super) fn concatenates(t: &str) -> bool {
    t.contains('+') || t.contains("||") || t.contains("-join") || t.contains("concat")
}

/// The text with concatenation operators and spacing around them removed.
pub(super) fn joined(t: &str) -> String {
    static JOIN_RX: LazyLock<Regex> = LazyLock::new(|| rx(r"\s*(\|\||\+|-join)\s*"));
    JOIN_RX.replace_all(t, "").into_owned()
}

/// Expand the environment references a shell would (`$env:x`, `%x%`, `~`).
pub(super) fn expand_env(token: &str) -> String {
    let mut out = token.to_string();
    for (name, value) in std::env::vars() {
        let value = normalize(&value);
        let lower = name.to_lowercase();
        for pattern in [format!("$env:{lower}"), format!("%{lower}%")] {
            if out.contains(&pattern) {
                out = out.replace(&pattern, &value);
            }
        }
    }
    if let Some(rest) = out.strip_prefix('~')
        && let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    {
        out = format!("{}{rest}", normalize(&home.to_string_lossy()));
    }
    out
}

/// `a/b/../c/./d` -> `a/c/d` (lexically, keeping a leading drive or `/`).
pub(super) fn lexical(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (i, seg) in path.split('/').enumerate() {
        if seg == "." || (seg.is_empty() && i > 0 && !(i == 1 && path.starts_with("//"))) {
            continue;
        }
        // Windows ignores trailing spaces, so `.. ` is a parent reference too.
        if seg.trim_end_matches(' ') == ".." {
            if parts.len() > 1 {
                parts.pop();
            }
            continue;
        }
        parts.push(seg);
    }
    parts.join("/")
}

/// Whether a path token resolves (lexically, and through the real file
/// system when it exists - which also expands 8.3 short names) to a
/// location `check` reports as the data folder.
pub(super) fn resolved_paths(token: &str, working_folder: &str) -> Vec<String> {
    let expanded = expand_env(token);
    let b = expanded.as_bytes();
    // `c:` alone (drive-relative) is the process's own directory on that drive: not resolved.
    let is_abs = expanded.starts_with('/') || (b.len() >= 3 && b[1] == b':' && b[2] == b'/');
    if b.len() >= 2 && b[1] == b':' && !is_abs {
        return Vec::new();
    }
    let looks_like_path =
        is_abs || expanded.contains('/') || expanded.starts_with('.') || expanded.contains('~');
    if !looks_like_path || expanded.starts_with('-') {
        return Vec::new();
    }
    let full = if is_abs || working_folder.is_empty() {
        expanded
    } else {
        format!("{}/{expanded}", working_folder.trim_end_matches('/'))
    };
    let mut out = vec![lexical(&full)];
    if let Some(real) = real_path(&full) {
        out.push(real);
    }
    out
}

/// The file system's own spelling of an existing path: 8.3 short names
/// expanded, links followed, normalized and without the `//?/` prefix.
/// `None` when the path does not exist.
pub(super) fn real_path(path: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    let n = normalize(&real.to_string_lossy());
    Some(n.strip_prefix("//?/").map(str::to_string).unwrap_or(n))
}

/// A glob segment (`com.american*`, `americ?n*.db`) as an anchored regex.
pub(super) fn glob_regex(segment: &str) -> Option<Regex> {
    if !segment.contains(['*', '?', '[']) {
        return None;
    }
    let mut pattern = String::from("^");
    for c in segment.chars() {
        match c {
            '*' => pattern.push_str(".*"),
            '?' => pattern.push('.'),
            '[' | ']' => pattern.push(c),
            c => pattern.push_str(&regex::escape(&c.to_string())),
        }
    }
    pattern.push('$');
    Regex::new(&pattern).ok()
}

/// An 8.3 short name (`com~1.ame`, `americ~1.db`) whose stem could abbreviate `name`.
pub(super) fn short_name_of(segment: &str, name: &str) -> bool {
    let Some((stem, rest)) = segment.split_once('~') else {
        return false;
    };
    let digits = rest.split('.').next().unwrap_or("");
    if stem.is_empty() || digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let squashed: String = name.chars().filter(|c| *c != '.').collect();
    name.starts_with(stem) || squashed.starts_with(stem)
}

/// Lower-case, `/` separators, quotes and `^` escapes dropped, whitespace collapsed.
pub(super) fn normalize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '`' | '^'))
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn collect_strings(v: &Value, path_like_only: bool, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            if !path_like_only || (s.len() <= 1024 && !s.contains('\n')) {
                out.push(normalize(s));
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|i| collect_strings(i, path_like_only, out)),
        Value::Object(map) => map
            .values()
            .for_each(|i| collect_strings(i, path_like_only, out)),
        _ => {}
    }
}

/// Whether `t` names the data folder `marker` (or the database file) other
/// than inside one employee workspace (`<data>/workspaces/<name>/...`), which
/// is where AI employees legitimately work.
pub(super) fn touches_app_data(t: &str, marker: &str) -> bool {
    t.match_indices(marker).any(|(i, _)| {
        if marker.ends_with(".db") {
            return true;
        }
        let rest = &t[i + marker.len()..];
        let path = rest.split(' ').next().unwrap_or("");
        let Some(inside) = path.strip_prefix("/workspaces/") else {
            return true;
        };
        inside.is_empty() || inside.starts_with('.') || inside.contains("/..")
    })
}
