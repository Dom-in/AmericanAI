//! Repository metadata: pull-request templates, CODEOWNERS, LICENSE files,
//! the remote default branch and the commit convention seen in history.

use crate::profile::{
    CodeOwnerRule, CodeOwners, CommitConvention, CommitStyle, FolderLicence, ScopeRule,
};
use crate::source::{RepoFiles, SourceRef, read_repo_text};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

const PR_TEMPLATE_NAMES: &[&str] = &[
    ".github/pull_request_template.md",
    ".github/PULL_REQUEST_TEMPLATE.md",
    "pull_request_template.md",
    "PULL_REQUEST_TEMPLATE.md",
    "docs/pull_request_template.md",
    "docs/PULL_REQUEST_TEMPLATE.md",
];

pub(crate) fn pr_templates(files: &RepoFiles) -> Vec<String> {
    let mut out: Vec<String> = files
        .files
        .iter()
        .filter(|f| {
            PR_TEMPLATE_NAMES.iter().any(|n| f.eq_ignore_ascii_case(n))
                || f.to_ascii_lowercase()
                    .starts_with(".github/pull_request_template/")
                    && f.to_ascii_lowercase().ends_with(".md")
        })
        .cloned()
        .collect();
    out.sort();
    out
}

pub(crate) fn codeowners(root: &Path, notes: &mut Vec<String>) -> Option<CodeOwners> {
    for rel in [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"] {
        match read_repo_text(root, rel, 256 * 1024) {
            Ok(Some(t)) => {
                let rules = t
                    .text
                    .lines()
                    .enumerate()
                    .filter_map(|(i, l)| {
                        let l = l.split('#').next().unwrap_or("").trim();
                        let mut parts = l.split_whitespace();
                        let pattern = parts.next()?.to_string();
                        let owners: Vec<String> = parts.take(20).map(str::to_string).collect();
                        Some(CodeOwnerRule {
                            pattern,
                            owners,
                            line: u32::try_from(i + 1).unwrap_or(u32::MAX),
                        })
                    })
                    .take(500)
                    .collect();
                return Some(CodeOwners { file: t.rel, rules });
            }
            Ok(None) => {}
            Err(e) => notes.push(e.to_string()),
        }
    }
    None
}

/// Licence named by the first lines of a LICENSE file.
fn licence_from_text(text: &str) -> Option<&'static str> {
    let head: String = text
        .lines()
        .take(12)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let table: &[(&str, &str)] = &[
        ("GNU AFFERO GENERAL PUBLIC LICENSE", "AGPL-3.0"),
        ("GNU LESSER GENERAL PUBLIC LICENSE", "LGPL"),
        ("GNU GENERAL PUBLIC LICENSE", "GPL"),
        ("MIT LICENSE", "MIT"),
        ("PERMISSION IS HEREBY GRANTED, FREE OF CHARGE", "MIT"),
        ("APACHE LICENSE", "Apache-2.0"),
        ("MOZILLA PUBLIC LICENSE", "MPL-2.0"),
        ("BSD 3-CLAUSE", "BSD-3-Clause"),
        ("BSD 2-CLAUSE", "BSD-2-Clause"),
        ("ISC LICENSE", "ISC"),
        ("THIS IS FREE AND UNENCUMBERED SOFTWARE", "Unlicense"),
    ];
    table
        .iter()
        .find(|(k, _)| head.contains(k))
        .map(|(_, v)| *v)
}

/// LICENSE / COPYING files at the root and up to two folders deep.
pub(crate) fn licence_files(
    root: &Path,
    files: &RepoFiles,
    notes: &mut Vec<String>,
) -> Vec<FolderLicence> {
    let mut out = Vec::new();
    for f in &files.files {
        let depth = f.matches('/').count();
        let name = f.rsplit('/').next().unwrap_or("").to_ascii_uppercase();
        let is_licence = ["LICENSE", "LICENCE", "COPYING"].iter().any(|n| {
            name == *n || name.starts_with(&format!("{n}.")) || name.starts_with(&format!("{n}-"))
        });
        if depth > 2 || !is_licence {
            continue;
        }
        match read_repo_text(root, f, 16 * 1024) {
            Ok(Some(t)) => {
                let folder = f
                    .rsplit_once('/')
                    .map(|(d, _)| format!("{d}/"))
                    .unwrap_or_default();
                let licence = licence_from_text(&t.text).unwrap_or("unrecognised licence text");
                out.push(FolderLicence {
                    folder,
                    licence: licence.to_string(),
                    source: SourceRef::new(t.rel, 1),
                });
            }
            Ok(None) => {}
            Err(e) => notes.push(e.to_string()),
        }
    }
    out
}

fn same_dir(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// The branch `origin/HEAD` points at, read from the checkout's git files.
/// `Ok(None)` when it is not recorded (no clone remote, or never fetched).
pub(crate) fn origin_head(root: &Path) -> crate::error::KitResult<Option<String>> {
    fn read(p: &Path) -> crate::error::KitResult<Option<String>> {
        match std::fs::read_to_string(p) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(crate::source::io_err(p, e)),
        }
    }
    let dot_git = root.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // A worktree: `.git` is a file naming its git dir; refs live in the common dir.
        let Some(text) = read(&dot_git)? else {
            return Ok(None);
        };
        let Some(gitdir) = text.trim().strip_prefix("gitdir:") else {
            return Ok(None);
        };
        // Only git's own worktree layout is followed: `<repo>/.git/worktrees/<name>`
        // with a `commondir` pointing back at that `.git` folder.
        let gitdir = root.join(gitdir.trim());
        let norm = gitdir.to_string_lossy().replace('\\', "/");
        let Some(common) = norm
            .rsplit_once("/.git/worktrees/")
            .map(|(repo, _)| format!("{repo}/.git"))
        else {
            return Ok(None);
        };
        match read(&gitdir.join("commondir"))? {
            Some(c) if same_dir(&gitdir.join(c.trim()), Path::new(&common)) => {
                std::path::PathBuf::from(common)
            }
            _ => return Ok(None),
        }
    };
    let Some(text) = read(&git_dir.join("refs/remotes/origin/HEAD"))? else {
        return Ok(None);
    };
    Ok(text
        .trim()
        .strip_prefix("ref: refs/remotes/origin/")
        .map(str::trim)
        .filter(|b| !b.is_empty() && b.len() <= 100)
        .map(str::to_string))
}

static CONVENTIONAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-z][a-z0-9-]{0,19})(\([^)\s][^)]{0,40}\))?!?: \S").expect("constant regex")
});
static MERGE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Merge (?:pull request )?#\d+(?: from \S+)?:?\s*").expect("constant regex")
});

/// Parse a conventional subject into (type, has_scope).
pub(crate) fn conventional_parts(subject: &str) -> Option<(String, bool)> {
    let c = CONVENTIONAL.captures(subject)?;
    Some((c[1].to_string(), c.get(2).is_some()))
}

/// Combine CONTRIBUTING's statement and recent history into a convention.
pub(crate) fn commit_convention(
    documented: bool,
    template: Option<crate::source::Sourced<String>>,
    example: Option<String>,
    subjects: &[String],
) -> CommitConvention {
    let mut c = CommitConvention {
        template,
        example,
        ..CommitConvention::default()
    };
    let cleaned: Vec<String> = subjects
        .iter()
        .map(|s| MERGE_PREFIX.replace(s.trim(), "").to_string())
        .filter(|s| !s.is_empty() && !s.starts_with("Merge ") && !s.starts_with("Revert \""))
        .collect();
    let mut matched = 0usize;
    let mut scoped = 0usize;
    for s in &cleaned {
        if let Some((ty, scope)) = conventional_parts(s) {
            matched += 1;
            scoped += usize::from(scope);
            if !c.types.contains(&ty) {
                c.types.push(ty);
            }
        }
    }
    if let Some((ty, _)) = c.example.as_deref().and_then(conventional_parts) {
        if !c.types.contains(&ty) {
            c.types.push(ty);
        }
    }
    c.types.sort();
    if !cleaned.is_empty() {
        let pct = (matched * 100 / cleaned.len()).min(100);
        c.history_match_percent = Some(u8::try_from(pct).unwrap_or(100));
    }
    let history_says = cleaned.len() >= 5 && matched * 100 >= cleaned.len() * 60;
    if documented {
        c.style = CommitStyle::Conventional;
        c.evidence.push(match &c.template {
            Some(t) => format!("CONTRIBUTING documents `{}` ({})", t.value, t.source),
            None => "CONTRIBUTING asks for Conventional Commits".to_string(),
        });
    } else if history_says {
        c.style = CommitStyle::Conventional;
    }
    if let Some(p) = c.history_match_percent {
        c.evidence.push(format!(
            "{p}% of the last {} commit subjects follow type(scope): summary",
            cleaned.len()
        ));
    }
    let template_scoped = c.template.as_ref().is_some_and(|t| t.value.contains('('));
    if template_scoped || (matched >= 5 && scoped * 100 >= matched * 80) {
        c.scope = ScopeRule::Expected;
    }
    c
}
