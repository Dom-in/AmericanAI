//! git aliases from the repository's own config (`.git/config`).
//!
//! An employee can write `git config alias.tidy "clean -fdx"` and later run
//! `git tidy`. The guard reads the `[alias]` section of the repository that
//! the command runs in, so `git tidy` is read as `git clean -fdx`. The file is
//! untrusted input: it is only read as text (at most [`MAX_BYTES`]), its
//! aliases can only add findings, and each expansion counts towards the
//! guard's nesting limit. Not read: the user's global `~/.gitconfig`, the
//! system config and `include.path` / `includeIf` files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Config files larger than this are not read.
pub const MAX_BYTES: u64 = 256 * 1024;
/// At most this many aliases are taken from one file.
const MAX_ALIASES: usize = 500;

/// The aliases of the repository containing `cwd`, looking no higher than
/// `root` (the workspace). Unreadable or missing config: no aliases.
pub fn repo_aliases(cwd: &Path, root: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for config in config_files(cwd, root) {
        if let Some(text) = read_small(&config) {
            for (k, v) in parse_aliases(&text) {
                if out.len() >= MAX_ALIASES {
                    break;
                }
                out.entry(k).or_insert(v);
            }
        }
    }
    out
}

/// The repository config file(s) for `cwd`: the nearest `.git` at or above
/// it, within `root`. A worktree's `.git` file points at its git dir, whose
/// `commondir` holds the shared config.
fn config_files(cwd: &Path, root: &Path) -> Vec<PathBuf> {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        if !d.starts_with(root) {
            break;
        }
        let dot_git = d.join(".git");
        if dot_git.is_dir() {
            return vec![dot_git.join("config")];
        }
        if dot_git.is_file() {
            let Some(text) = read_small(&dot_git) else {
                return vec![];
            };
            let Some(gitdir) = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("gitdir:"))
                .map(|g| d.join(g.trim()))
            else {
                return vec![];
            };
            let mut files = vec![gitdir.join("config")];
            if let Some(common) = read_small(&gitdir.join("commondir")) {
                files.push(gitdir.join(common.trim()).join("config"));
            }
            return files;
        }
        dir = d.parent();
    }
    vec![]
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// `name -> value` for every `[alias]` entry, the last one winning as in git.
pub fn parse_aliases(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut in_alias = false;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let mut rest = line.trim_start();
        if rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                in_alias = false;
                continue;
            };
            let header = rest[1..end].trim();
            in_alias = header.eq_ignore_ascii_case("alias");
            rest = rest[end + 1..].trim_start();
        }
        if !in_alias || rest.is_empty() || rest.starts_with(['#', ';']) {
            continue;
        }
        let Some((key, value)) = rest.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            continue;
        }
        let mut raw = value.to_string();
        // A backslash at the end of the line continues the value.
        while raw.trim_end().ends_with('\\') && !raw.trim_end().ends_with("\\\\") {
            let trimmed = raw.trim_end();
            raw = trimmed[..trimmed.len() - 1].to_string();
            match lines.next() {
                Some(next) => raw.push_str(next),
                None => break,
            }
        }
        out.insert(key, unquote(&raw));
    }
    out
}

/// A git config value: quotes removed, escapes applied, comments cut.
fn unquote(raw: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = raw.trim().chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('b') => {
                    out.pop();
                }
                Some(other) => out.push(other),
                None => {}
            },
            '#' | ';' if !quoted => break,
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_alias_section_only() {
        let text = r#"
[core]
	tidy = not-an-alias
[alias]
	tidy = clean -fdx ; a comment
	Wipe = "reset --hard"
	sh = "!rm -rf build"
	long = push \
	  --force
[ALIAS] st = status
[remote "origin"]
	url = x
"#;
        let a = parse_aliases(text);
        assert_eq!(a["tidy"], "clean -fdx");
        assert_eq!(a["wipe"], "reset --hard");
        assert_eq!(a["sh"], "!rm -rf build");
        assert_eq!(
            a["long"].split_whitespace().collect::<Vec<_>>(),
            ["push", "--force"]
        );
        assert_eq!(a["st"], "status");
        assert_eq!(a.len(), 5);
    }

    #[test]
    fn finds_the_config_of_a_repo_and_of_a_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join(".git/config"), "[alias]\n tidy = clean -fd\n").unwrap();
        assert_eq!(repo_aliases(&repo.join("src"), root)["tidy"], "clean -fd");

        let wt = root.join("wt");
        let gitdir = repo.join(".git/worktrees/wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(repo_aliases(&wt, root)["tidy"], "clean -fd");

        // Nothing above the workspace is read.
        assert!(repo_aliases(root, &repo.join("src")).is_empty());
    }

    #[test]
    fn oversized_config_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        let mut text = String::from("[alias]\n tidy = clean -fd\n");
        text.push_str(&"#".repeat(MAX_BYTES as usize));
        std::fs::write(dir.path().join(".git/config"), text).unwrap();
        assert!(repo_aliases(dir.path(), dir.path()).is_empty());
    }
}
