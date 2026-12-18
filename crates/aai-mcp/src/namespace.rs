//! Tool namespacing.
//!
//! Every external tool is exposed as `mcp.<server-slug>.<tool>`. The prefix
//! keeps external tools apart from built-in ones, the slug keeps servers apart
//! from each other, and an exposed name, once assigned, is never reused for a
//! different tool.

use std::collections::HashSet;

/// First segment of every exposed tool name.
pub const PREFIX: &str = "mcp";

const MAX_SLUG: usize = 32;
const MAX_SEGMENT: usize = 80;

/// Lowercase `[a-z0-9-]` identifier derived from a server's display name.
pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= MAX_SLUG {
            break;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "server".to_string()
    } else {
        slug
    }
}

/// `base`, or `base-2`, `base-3`, ... whichever is not taken yet.
pub fn unique_slug(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| base.to_string())
}

/// The tool part of an exposed name: the server's tool name restricted to `[A-Za-z0-9_.-]`.
pub fn tool_segment(name: &str) -> String {
    let mapped: String = name
        .chars()
        .take(MAX_SEGMENT)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches('.');
    if trimmed.is_empty() {
        "tool".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Choose the exposed name for a tool.
///
/// `taken` holds names already assigned (to any server's tools) and `reserved`
/// the names of built-in tools; both are compared case-insensitively so a
/// server cannot shadow `Fs.Read` with `fs.read`. Collisions get a numeric suffix.
pub fn assign_exposed_name(
    slug: &str,
    tool_name: &str,
    taken: &HashSet<String>,
    reserved: &HashSet<String>,
) -> String {
    let base = format!("{PREFIX}.{slug}.{}", tool_segment(tool_name));
    let clashes = |candidate: &str| {
        let lower = candidate.to_ascii_lowercase();
        taken.contains(&lower) || reserved.contains(&lower)
    };
    if !clashes(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}_{n}"))
        .find(|candidate| !clashes(candidate))
        .unwrap_or(base)
}

/// Split `mcp.<slug>.<tool>` into slug and tool segment.
pub fn parse_exposed(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix(PREFIX)?.strip_prefix('.')?;
    let (slug, tool) = rest.split_once('.')?;
    (!slug.is_empty() && !tool.is_empty()).then_some((slug, tool))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn slugs_are_lowercase_ascii_and_bounded() {
        assert_eq!(slugify("GitHub (work)"), "github-work");
        assert_eq!(slugify("  ../../etc  "), "etc");
        assert_eq!(slugify("日本語"), "server");
        assert!(slugify(&"a".repeat(200)).len() <= MAX_SLUG);
        assert_eq!(
            unique_slug("github", &set(&["github", "github-2"])),
            "github-3"
        );
    }

    #[test]
    fn tool_names_are_namespaced_and_restricted() {
        let none = HashSet::new();
        assert_eq!(
            assign_exposed_name("gh", "create_issue", &none, &none),
            "mcp.gh.create_issue"
        );
        assert_eq!(
            assign_exposed_name("gh", "admin.tools.list", &none, &none),
            "mcp.gh.admin.tools.list"
        );
        assert_eq!(
            assign_exposed_name("gh", "rm -rf /; echo", &none, &none),
            "mcp.gh.rm_-rf____echo"
        );
        assert_eq!(assign_exposed_name("gh", "", &none, &none), "mcp.gh.tool");
    }

    #[test]
    fn collisions_get_a_suffix() {
        let taken = set(&["mcp.gh.a_b"]);
        assert_eq!(
            assign_exposed_name("gh", "a b", &taken, &HashSet::new()),
            "mcp.gh.a_b_2"
        );
        let taken = set(&["mcp.gh.a_b", "mcp.gh.a_b_2"]);
        assert_eq!(
            assign_exposed_name("gh", "a/b", &taken, &HashSet::new()),
            "mcp.gh.a_b_3"
        );
    }

    #[test]
    fn built_in_names_cannot_be_shadowed() {
        let reserved = set(&["mcp.status.get", "fs.read"]);
        // Even a built-in that itself lives under `mcp.` is protected, case-insensitively.
        assert_eq!(
            assign_exposed_name("status", "GET", &HashSet::new(), &reserved),
            "mcp.status.GET_2"
        );
        // Names outside the prefix can never be produced at all.
        assert!(
            assign_exposed_name("fs", "read", &HashSet::new(), &reserved).starts_with("mcp.fs.")
        );
    }

    #[test]
    fn exposed_names_parse_back() {
        assert_eq!(
            parse_exposed("mcp.gh.admin.tools.list"),
            Some(("gh", "admin.tools.list"))
        );
        assert_eq!(parse_exposed("fs.read"), None);
        assert_eq!(parse_exposed("mcp.gh"), None);
        assert_eq!(parse_exposed("mcpx.gh.t"), None);
    }
}
