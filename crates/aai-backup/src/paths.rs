//! Archive entry names and exclusion patterns.
//!
//! Every name that is read from an archive passes [`validate_entry_path`]
//! before anything is created on disk. The rules are stricter than any one
//! platform needs, so an archive is safe to restore on Windows regardless of
//! where it was written: relative, forward-slash separated, no `.`/`..`, no
//! drive letters or alternate data streams, no Windows device names.

use crate::error::{BackupError, BackupResult};

/// Archive path of the database copy.
pub const DB_ENTRY: &str = "db/americanai.db";
/// Archive path of the manifest (second to last entry).
pub const MANIFEST_ENTRY: &str = "manifest.json";
/// Archive path of the manifest's SHA-256 (last entry).
pub const MANIFEST_DIGEST_ENTRY: &str = "manifest.sha256";
/// Prefix of data-root files: `roots/<root name>/<relative path>`.
pub const ROOTS_PREFIX: &str = "roots/";

const MAX_PATH_BYTES: usize = 4096;
const MAX_COMPONENT_BYTES: usize = 255;

/// Directory names this crate creates next to live data. They are never
/// backed up, whatever the caller's roots and patterns say.
pub(crate) const INTERNAL_DIR_NAMES: [&str; 2] = [".aai-restore", ".aai-backup-work"];

/// Where an archive entry belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Database,
    Manifest,
    ManifestDigest,
    /// A file of a data root; `rel` is the validated path below the root.
    RootFile {
        root: String,
        rel: String,
    },
}

/// Why `name` may not be used as an archive entry, if it may not.
pub(crate) fn entry_path_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("empty path".into());
    }
    if name.len() > MAX_PATH_BYTES {
        return Some("path too long".into());
    }
    if name.starts_with('/') {
        return Some("absolute path".into());
    }
    if name.contains('\\') {
        return Some("backslash in path".into());
    }
    if name.contains(':') {
        return Some("colon in path (drive letter or alternate data stream)".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Some("control character in path".into());
    }
    for component in name.split('/') {
        if let Some(problem) = component_problem(component) {
            return Some(problem);
        }
    }
    None
}

fn component_problem(component: &str) -> Option<String> {
    if component.is_empty() {
        return Some("empty path component".into());
    }
    if component == "." || component == ".." {
        return Some("relative path component".into());
    }
    if component.len() > MAX_COMPONENT_BYTES {
        return Some("path component too long".into());
    }
    if component.ends_with(' ') || component.ends_with('.') {
        return Some("path component ends with a space or dot".into());
    }
    if component
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Some("character not allowed in Windows file names".into());
    }
    if is_windows_device_name(component) {
        return Some("Windows device name".into());
    }
    None
}

/// `CON`, `NUL`, `COM1`, `LPT9`, ... with or without an extension, any case.
fn is_windows_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            let mut chars = rest.chars();
            if let (Some(c), None) = (chars.next(), chars.next())
                && (c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}'))
            {
                return true;
            }
        }
    }
    false
}

/// Validate an entry name read from an archive.
pub(crate) fn validate_entry_path(name: &str) -> BackupResult<()> {
    match entry_path_problem(name) {
        Some(reason) => Err(BackupError::UnsafeEntry {
            entry: name.chars().take(200).collect(),
            reason,
        }),
        None => Ok(()),
    }
}

/// Validate and classify an entry name. Names outside the known layout are rejected.
pub(crate) fn classify_entry(name: &str) -> BackupResult<EntryKind> {
    validate_entry_path(name)?;
    if name == DB_ENTRY {
        return Ok(EntryKind::Database);
    }
    if name == MANIFEST_ENTRY {
        return Ok(EntryKind::Manifest);
    }
    if name == MANIFEST_DIGEST_ENTRY {
        return Ok(EntryKind::ManifestDigest);
    }
    if let Some(rest) = name.strip_prefix(ROOTS_PREFIX)
        && let Some((root, rel)) = rest.split_once('/')
        && root_name_problem(root).is_none()
    {
        return Ok(EntryKind::RootFile {
            root: root.to_string(),
            rel: rel.to_string(),
        });
    }
    Err(BackupError::UnexpectedEntry(
        name.chars().take(200).collect(),
    ))
}

/// Root names are restricted to `[a-z0-9_-]{1,64}` so they are safe as a
/// directory name on every platform and stable across machines.
pub(crate) fn root_name_problem(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > 64 {
        return Some("root name must be 1 to 64 characters".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Some("root name may only contain a-z, 0-9, '_' and '-'".into());
    }
    None
}

pub(crate) fn root_entry_path(root: &str, rel: &str) -> String {
    format!("{ROOTS_PREFIX}{root}/{rel}")
}

/// A set of exclusion patterns for one data root.
///
/// Syntax (matched case-insensitively against `/`-separated paths relative to
/// the root):
/// - a pattern without `/` matches a file or directory of that name at any
///   depth: `target`, `node_modules`, `*.tmp`;
/// - a pattern containing `/` is anchored at the root: `build/out`,
///   `cache/**`, `**/dist/*.map`;
/// - `*` matches within one path component, `?` one character, and a `**`
///   component any number of components (including none);
/// - a trailing `/` restricts the pattern to directories.
///
/// An excluded directory is skipped entirely.
#[derive(Debug, Clone, Default)]
pub struct ExcludeSet {
    patterns: Vec<Pattern>,
}

#[derive(Debug, Clone)]
struct Pattern {
    source: String,
    components: Vec<String>,
    anchored: bool,
    dir_only: bool,
}

impl ExcludeSet {
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> BackupResult<Self> {
        let mut out = Vec::with_capacity(patterns.len());
        for raw in patterns {
            let raw = raw.as_ref();
            let normalised = raw.trim().replace('\\', "/");
            let dir_only = normalised.ends_with('/');
            let body = normalised.trim_matches('/');
            if body.is_empty() {
                return Err(BackupError::Invalid(format!(
                    "empty exclusion pattern {raw:?}"
                )));
            }
            let components: Vec<String> = body.split('/').map(str::to_lowercase).collect();
            if components
                .iter()
                .any(|c| c.is_empty() || c == "." || c == "..")
            {
                return Err(BackupError::Invalid(format!(
                    "invalid exclusion pattern {raw:?}"
                )));
            }
            out.push(Pattern {
                source: raw.to_string(),
                anchored: components.len() > 1,
                components,
                dir_only,
            });
        }
        Ok(Self { patterns: out })
    }

    /// The pattern excluding `rel` (a `/`-separated path relative to the root), if any.
    pub fn matching_pattern(&self, rel: &str, is_dir: bool) -> Option<&str> {
        let lowered = rel.to_lowercase();
        let parts: Vec<&str> = lowered.split('/').collect();
        self.patterns
            .iter()
            .find(|p| {
                if p.dir_only && !is_dir {
                    return false;
                }
                if p.anchored {
                    match_components(&p.components, &parts)
                } else {
                    parts
                        .last()
                        .is_some_and(|name| match_component(&p.components[0], name))
                }
            })
            .map(|p| p.source.as_str())
    }

    pub fn is_excluded(&self, rel: &str, is_dir: bool) -> bool {
        self.matching_pattern(rel, is_dir).is_some()
    }
}

fn match_components(pattern: &[String], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((first, rest)) if first == "**" => {
            (0..=path.len()).any(|skip| match_components(rest, &path[skip..]))
        }
        Some((first, rest)) => match path.split_first() {
            Some((head, tail)) => match_component(first, head) && match_components(rest, tail),
            None => false,
        },
    }
}

/// Wildcard match of one path component: `*` = any run of characters, `?` = one character.
fn match_component(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_ordinary_relative_paths() {
        for ok in [
            "db/americanai.db",
            "roots/workspaces/acme/src/main.rs",
            "roots/skills/a b/c.d.e",
            "roots/w/.gitignore",
            "roots/w/console.log",
        ] {
            assert_eq!(entry_path_problem(ok), None, "{ok}");
        }
    }

    #[test]
    fn rejects_traversal_absolute_and_device_paths() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "roots/w/../../x",
            "roots/w/./x",
            "roots//x",
            "roots/w/",
            "C:/Windows/x",
            "roots/w/file.txt:stream",
            "roots\\w\\x",
            "roots/w/NUL",
            "roots/w/nul.txt",
            "roots/w/COM1",
            "roots/w/lpt9.log",
            "roots/w/aux",
            "roots/w/CON.tar.gz",
            "roots/w/trailing.",
            "roots/w/trailing ",
            "roots/w/a\0b",
            "roots/w/a\nb",
            "roots/w/what?",
            "roots/w/a*b",
            "roots/w/a|b",
        ] {
            assert!(
                entry_path_problem(bad).is_some(),
                "{bad:?} must be rejected"
            );
        }
        assert!(entry_path_problem(&"a/".repeat(3000)).is_some());
    }

    #[test]
    fn classifies_known_layout_and_rejects_everything_else() {
        assert_eq!(classify_entry(DB_ENTRY).unwrap(), EntryKind::Database);
        assert_eq!(classify_entry(MANIFEST_ENTRY).unwrap(), EntryKind::Manifest);
        assert_eq!(
            classify_entry(MANIFEST_DIGEST_ENTRY).unwrap(),
            EntryKind::ManifestDigest
        );
        assert_eq!(
            classify_entry("roots/workspaces/a/b.txt").unwrap(),
            EntryKind::RootFile {
                root: "workspaces".into(),
                rel: "a/b.txt".into()
            }
        );
        assert!(matches!(
            classify_entry("other/file"),
            Err(BackupError::UnexpectedEntry(_))
        ));
        assert!(matches!(
            classify_entry("roots/Bad Root/file"),
            Err(BackupError::UnexpectedEntry(_))
        ));
        assert!(matches!(
            classify_entry("roots/onlyroot"),
            Err(BackupError::UnexpectedEntry(_))
        ));
        assert!(matches!(
            classify_entry("roots/w/../x"),
            Err(BackupError::UnsafeEntry { .. })
        ));
    }

    #[test]
    fn root_names_are_restricted() {
        assert!(root_name_problem("workspaces").is_none());
        assert!(root_name_problem("skills_v2-a").is_none());
        for bad in ["", "Work", "a b", "a/b", "..", "é"] {
            assert!(root_name_problem(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn exclusion_patterns() {
        let set = ExcludeSet::new(&[
            "target",
            "*.tmp",
            "build/out",
            "cache/**",
            "**/dist/*.map",
            "logs/",
        ])
        .unwrap();
        assert!(set.is_excluded("target", true));
        assert!(set.is_excluded("proj/a/Target", true));
        assert!(set.is_excluded("x/y/z.TMP", false));
        assert!(!set.is_excluded("x/y/z.tmpl", false));
        assert!(set.is_excluded("build/out", true));
        assert!(!set.is_excluded("sub/build/out", true));
        assert!(set.is_excluded("cache/a/b/c", false));
        assert!(set.is_excluded("dist/app.map", false));
        assert!(set.is_excluded("a/b/dist/app.map", false));
        assert!(!set.is_excluded("a/b/dist/sub/app.map", false));
        assert!(set.is_excluded("x/logs", true));
        assert!(
            !set.is_excluded("x/logs", false),
            "trailing slash limits the pattern to directories"
        );
        assert_eq!(set.matching_pattern("a/target", true), Some("target"));
        assert!(!set.is_excluded("src/main.rs", false));
    }

    #[test]
    fn invalid_patterns_are_rejected() {
        assert!(ExcludeSet::new(&[""]).is_err());
        assert!(ExcludeSet::new(&["a/../b"]).is_err());
        assert!(ExcludeSet::new(&["/"]).is_err());
    }

    #[test]
    fn wildcards_within_a_component() {
        assert!(match_component("*", "anything"));
        assert!(match_component("a*c", "abbbc"));
        assert!(match_component("a?c", "abc"));
        assert!(!match_component("a?c", "ac"));
        assert!(match_component("*.log.*", "x.log.1"));
        assert!(!match_component("abc", "abcd"));
    }
}
