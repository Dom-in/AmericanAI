//! Package discovery for the repo map: Cargo crates (and the workspace
//! member list), npm packages, .NET projects, FiveM resources and Python
//! projects, each with a one-line purpose from its manifest or README.

use crate::gitignore::glob_match;
use crate::index::CodeIndex;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// One package found in the worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// `crate`, `npm`, `dotnet`, `fxresource` or `python`.
    pub kind: &'static str,
    pub name: String,
    /// Root-relative directory ("" for the root).
    pub dir: String,
    pub purpose: Option<String>,
    pub workspace_member: bool,
}

static XML_DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<Description>\s*(.*?)\s*</Description>").expect("valid xml pattern")
});
static FX_DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*description\s*\(?\s*["']([^"']+)["']"#).expect("valid fx pattern")
});

pub(crate) fn one_line(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let mut s: String = collapsed.chars().take(max - 1).collect();
        s.push('\u{2026}');
        s
    }
}

/// `key = "value"` inside `[section]` of a TOML file (single-line strings only).
pub(crate) fn toml_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            current = t.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        if current != section {
            continue;
        }
        let Some((k, v)) = t.split_once('=') else {
            continue;
        };
        if k.trim() == key {
            let v = v.trim();
            let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            return v[1..].split(quote).next().map(str::to_string);
        }
    }
    None
}

/// The `members = [...]` list of `[workspace]` (may span lines).
pub(crate) fn workspace_members(text: &str) -> Vec<String> {
    let mut in_workspace = false;
    let mut collecting = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.split('#').next().unwrap_or(line).trim();
        if !collecting && t.starts_with('[') {
            in_workspace = t == "[workspace]";
            continue;
        }
        let mut rest = t;
        if in_workspace && !collecting {
            match t.split_once('=') {
                Some((k, v)) if k.trim() == "members" => {
                    collecting = true;
                    rest = v;
                }
                _ => continue,
            }
        }
        if collecting {
            for part in rest.split(',') {
                let p = part
                    .trim()
                    .trim_matches(['[', ']'])
                    .trim()
                    .trim_matches('"');
                if !p.is_empty() {
                    out.push(p.to_string());
                }
            }
            if rest.contains(']') {
                collecting = false;
            }
        }
    }
    out
}

/// First prose line of a README (skipping headings, badges and HTML).
pub(crate) fn readme_purpose(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty()
                && !l.starts_with('#')
                && !l.starts_with('[')
                && !l.starts_with('!')
                && !l.starts_with('<')
                && !l.starts_with("```")
                && !l.starts_with('=')
                && !l.starts_with('-')
        })
        .map(|l| one_line(l, 160))
}

pub(crate) fn read(root: &Path, rel: &str) -> Result<String, String> {
    std::fs::read(root.join(rel))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| format!("(could not read {rel}: {e})"))
}

pub(crate) fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

pub(crate) fn dir_name<'a>(dir: &'a str, root: &'a str) -> &'a str {
    if dir.is_empty() {
        root
    } else {
        dir.rsplit('/').next().unwrap_or(dir)
    }
}

pub(crate) fn find_packages(root: &Path, index: &CodeIndex, members: &[String]) -> Vec<Package> {
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".".into());
    let mut out = Vec::new();
    for rel in index.files().keys() {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        let dir = parent(rel).to_string();
        let lower = base.to_ascii_lowercase();
        let (kind, name, purpose) = match lower.as_str() {
            "cargo.toml" => match read(root, rel) {
                Ok(t) => match toml_value(&t, "package", "name") {
                    Some(name) => ("crate", name, toml_value(&t, "package", "description")),
                    None => continue,
                },
                Err(e) => ("crate", dir_name(&dir, &root_name).to_string(), Some(e)),
            },
            "package.json" => match read(root, rel) {
                Ok(t) => match serde_json::from_str::<serde_json::Value>(&t) {
                    Ok(v) => (
                        "npm",
                        v["name"]
                            .as_str()
                            .unwrap_or(dir_name(&dir, &root_name))
                            .to_string(),
                        v["description"].as_str().map(str::to_string),
                    ),
                    Err(e) => (
                        "npm",
                        dir_name(&dir, &root_name).to_string(),
                        Some(format!("(package.json is not valid JSON: {e})")),
                    ),
                },
                Err(e) => ("npm", dir_name(&dir, &root_name).to_string(), Some(e)),
            },
            "fxmanifest.lua" | "__resource.lua" => {
                let purpose = match read(root, rel) {
                    Ok(t) => FX_DESCRIPTION.captures(&t).map(|c| c[1].to_string()),
                    Err(e) => Some(e),
                };
                (
                    "fxresource",
                    dir_name(&dir, &root_name).to_string(),
                    purpose,
                )
            }
            "pyproject.toml" => match read(root, rel) {
                Ok(t) => (
                    "python",
                    toml_value(&t, "project", "name")
                        .unwrap_or_else(|| dir_name(&dir, &root_name).to_string()),
                    toml_value(&t, "project", "description"),
                ),
                Err(e) => ("python", dir_name(&dir, &root_name).to_string(), Some(e)),
            },
            _ if lower.ends_with(".csproj") => {
                let purpose = match read(root, rel) {
                    Ok(t) => XML_DESCRIPTION.captures(&t).map(|c| c[1].to_string()),
                    Err(e) => Some(e),
                };
                (
                    "dotnet",
                    base[..base.len() - ".csproj".len()].to_string(),
                    purpose,
                )
            }
            _ => continue,
        };
        let purpose = purpose
            .map(|p| one_line(&p, 160))
            .filter(|p| !p.is_empty())
            .or_else(|| {
                let readme = if dir.is_empty() {
                    "README.md".to_string()
                } else {
                    format!("{dir}/README.md")
                };
                index
                    .file(&readme)
                    .and_then(|_| read(root, &readme).ok())
                    .and_then(|t| readme_purpose(&t))
            });
        let workspace_member = kind == "crate"
            && members
                .iter()
                .any(|m| glob_match(m.trim_end_matches('/'), &dir));
        out.push(Package {
            kind,
            name,
            dir,
            purpose,
            workspace_member,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_helpers() {
        let t = "[workspace]\nmembers = [\n  \"crates/a\", # x\n  \"crates/b\",\n]\n[package]\nname = \"x\"\ndescription = 'Does x'\n";
        assert_eq!(workspace_members(t), vec!["crates/a", "crates/b"]);
        assert_eq!(
            toml_value(t, "package", "description").as_deref(),
            Some("Does x")
        );
        assert_eq!(
            workspace_members("[workspace]\nmembers = [\"a\", \"b/*\"]\n"),
            vec!["a", "b/*"]
        );
        assert_eq!(
            readme_purpose("# T\n\n[![b](x)](y)\nDoes things.\n").as_deref(),
            Some("Does things.")
        );
    }
}
