//! The change set a run leaves in the worktree, taken from git after the CLI
//! has exited. This, not the CLI's own report, is what goes to review.
//!
//! git runs hermetically: no system or global config, `core.fsmonitor` off,
//! no external diff drivers or textconv, so nothing the vendor CLI may have
//! written into the repository's configuration gets executed here.

use crate::error::{ExtAgentError, ExtResult};
use crate::launch::{ExitKind, LaunchPlan, StdinSource, launch};
use crate::paths::{Worktree, resolve_executable};
use crate::policy::OwnFolder;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_STATUS_BYTES: usize = 1024 * 1024;
/// Path names only, of everything an own folder holds.
const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Path relative to the worktree, `/`-separated.
    pub path: String,
    /// git's two-letter porcelain status (`" M"`, `"??"`, `"R "`, ...).
    pub status: String,
    /// The previous path of a rename or copy.
    pub from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub files: Vec<ChangedFile>,
    /// `git diff HEAD` of tracked files. Untracked files are listed in
    /// `files` with status `??`; their content is not in this text.
    pub diff: String,
    pub diff_truncated: bool,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

#[cfg(windows)]
const NULL_DEVICE: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

fn git_env() -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = ["PATH", "SYSTEMROOT", "TEMP", "TMP", "HOME"]
        .iter()
        .filter_map(|n| std::env::var_os(n).map(|v| ((*n).into(), v)))
        .collect();
    for (k, v) in [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", NULL_DEVICE),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("NO_COLOR", "1"),
    ] {
        env.push((k.into(), v.into()));
    }
    env
}

async fn git(worktree: &Worktree, args: &[&str], cap: usize) -> ExtResult<(String, bool)> {
    let program = resolve_executable("git", std::env::var_os("PATH").as_deref())?;
    let mut full: Vec<OsString> = [
        "-c",
        "core.fsmonitor=false",
        // Never a stored login (see aai-git's hardening): this git is local only.
        "-c",
        "credential.helper=",
        "-c",
        "core.quotepath=false",
        "-c",
        "diff.external=",
        "-c",
        "core.attributesFile=",
        // A submodule's own config (filters, fsmonitor) is out of reach of
        // `check_repo_config`: never enter submodules.
        "-c",
        "submodule.recurse=false",
        "-c",
        "diff.ignoreSubmodules=all",
        "-c",
        "status.submoduleSummary=false",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    full.extend(args.iter().map(OsString::from));
    let plan = LaunchPlan {
        program,
        args: full,
        cwd: worktree.path().to_path_buf(),
        env: git_env(),
        stdin: StdinSource::Null,
        timeout: GIT_TIMEOUT,
        max_stdout_bytes: cap,
        max_stderr_bytes: 16 * 1024,
    };
    let out = launch(&plan, &CancellationToken::new()).await?;
    match out.exit {
        ExitKind::Exited(Some(0)) => Ok((out.stdout, out.stdout_truncated)),
        ExitKind::TimedOut | ExitKind::Stopped { .. } | ExitKind::TurnEnded => Err(
            ExtAgentError::ProcessControl(format!("git {} timed out", args.join(" "))),
        ),
        ExitKind::Exited(code) => Err(ExtAgentError::ProcessControl(format!(
            "git {} failed ({code:?}): {}",
            args.join(" "),
            out.stderr.trim()
        ))),
    }
}

/// Repository config keys that make `git status`/`git diff` run programs
/// (clean/smudge filters, textconv, diff commands, fsmonitor) or pull in
/// other files. The vendor CLI runs with the owner's rights and could have
/// written them, so their presence stops the automatic change set.
fn dangerous_config_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("filter.")
        || k.starts_with("include.")
        || k.starts_with("includeif.")
        || k == "core.fsmonitor"
        || k == "core.attributesfile"
        || (k.starts_with("diff.") && (k.ends_with(".textconv") || k.ends_with(".command")))
}

/// Refuse to diff a repository whose config could run programs.
pub async fn check_repo_config(worktree: &Worktree) -> ExtResult<()> {
    let (out, _) = git(
        worktree,
        &["config", "--list", "--name-only", "--show-scope"],
        MAX_STATUS_BYTES,
    )
    .await?;
    // Only what the repository can carry: our own `-c` overrides show up
    // with scope "command" and are the safe values.
    let bad: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(scope, _)| matches!(*scope, "local" | "worktree"))
        .map(|(_, k)| k.trim())
        .filter(|k| !k.is_empty() && dangerous_config_key(k))
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(ExtAgentError::PolicyDenied(format!(
            "the repository's git config defines {}; AmericanAI will not run git there automatically. Review the worktree by hand",
            bad.join(", ")
        )))
    }
}

/// Collect the change set of `worktree`. `max_diff_bytes` bounds the diff text.
pub async fn change_set(worktree: &Worktree, max_diff_bytes: usize) -> ExtResult<ChangeSet> {
    check_repo_config(worktree).await?;
    let (status, status_truncated) = git(
        worktree,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
        MAX_STATUS_BYTES,
    )
    .await?;
    if status_truncated {
        return Err(ExtAgentError::ProcessControl(
            "git status output exceeded 1 MiB; review the worktree by hand".into(),
        ));
    }
    let files = parse_porcelain_z(&status);
    let (diff, diff_truncated) = if files.iter().any(|f| f.status != "??") {
        git(
            worktree,
            &[
                "diff",
                "--ignore-submodules=all",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "HEAD",
            ],
            max_diff_bytes,
        )
        .await?
    } else {
        (String::new(), false)
    };
    Ok(ChangeSet {
        files,
        diff,
        diff_truncated,
    })
}

/// Parse `git status --porcelain=v1 -z`.
pub fn parse_porcelain_z(raw: &str) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut parts = raw.split('\0').filter(|p| !p.is_empty());
    while let Some(entry) = parts.next() {
        if entry.len() < 4 || !entry.is_char_boundary(2) {
            tracing::warn!(entry, "unexpected git status entry");
            continue;
        }
        let status = entry[..2].to_string();
        let path = entry[3..].to_string();
        let from = if status.starts_with(['R', 'C']) {
            parts.next().map(str::to_string)
        } else {
            None
        };
        files.push(ChangedFile { path, status, from });
    }
    files
}

/// Paths through which a repository can make a vendor CLI run its own code
/// (hooks, MCP servers, plugins). A branch touching them gets a warning.
pub const REPO_CONFIG_PATHS: &[&str] = &[
    ".claude/",
    ".mcp.json",
    ".gemini/",
    ".codex/",
    ".muse/",
    ".vibe/",
    ".agents/",
    ".agent/",
    // Changes which repositories are pulled in as submodules, and from where.
    ".gitmodules",
];

/// Whether a worktree-relative path is repository-supplied agent config.
pub fn is_repo_config_path(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    REPO_CONFIG_PATHS.iter().any(|c| {
        if let Some(dir) = c.strip_suffix('/') {
            p == dir || p.starts_with(c)
        } else {
            p == *c
        }
    })
}

/// Repository agent-config files on disk that `git status` does not show:
/// ignored (`.gitignore`, `.git/info/exclude`, `core.excludesFile`) or
/// tracked but masked with `--skip-worktree` / `--assume-unchanged`. A CLI
/// loads them all the same, so they count as changed agent config.
pub async fn hidden_repo_config(worktree: &Worktree) -> ExtResult<Vec<String>> {
    check_repo_config(worktree).await?;
    let specs: Vec<String> = REPO_CONFIG_PATHS
        .iter()
        .map(|p| format!(":(icase){}", p.trim_end_matches('/')))
        .collect();
    let with_specs = |head: &[&'static str]| -> Vec<String> {
        head.iter()
            .map(|s| (*s).to_string())
            .chain(std::iter::once("--".to_string()))
            .chain(specs.iter().cloned())
            .collect()
    };
    let status_args = with_specs(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--ignored=matching",
        "--untracked-files=all",
        "--ignore-submodules=all",
    ]);
    let ls_args = with_specs(&["ls-files", "-v", "-z"]);
    let mut hidden = Vec::new();
    for (args, masked) in [(status_args, false), (ls_args, true)] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (out, truncated) = git(worktree, &args, MAX_STATUS_BYTES).await?;
        if truncated {
            return Err(ExtAgentError::ProcessControl(
                "git output about agent config exceeded 1 MiB; review the worktree by hand".into(),
            ));
        }
        if masked {
            // `ls-files -v`: tag `S` = skip-worktree, lower case = assume-unchanged.
            hidden.extend(out.split('\0').filter_map(|e| {
                let (tag, path) = e.split_once(' ')?;
                let masked = tag == "S" || tag.chars().any(|c| c.is_ascii_lowercase());
                masked.then(|| path.to_string())
            }));
        } else {
            hidden.extend(
                parse_porcelain_z(&out)
                    .into_iter()
                    .filter(|f| f.status == "!!")
                    .map(|f| f.path),
            );
        }
    }
    hidden.retain(|p| is_repo_config_path(p));
    Ok(hidden)
}

/// Instruction files the CLIs load by themselves. In a connected repository
/// they are the repository's content; in a folder AmericanAI made they can
/// only come from an earlier run.
pub(crate) const INSTRUCTION_FILES: &[&str] = &[
    "claude.md",
    "claude.local.md",
    "agents.md",
    "agents.override.md",
    "gemini.md",
    "copilot-instructions.md",
];

/// Whether any part of `path` is configuration or instructions an agent CLI
/// loads by itself, at any depth. Used for folders AmericanAI made itself.
pub fn is_agent_file(path: &str) -> bool {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.split('/').any(|part| {
        INSTRUCTION_FILES.contains(&part)
            || REPO_CONFIG_PATHS
                .iter()
                .any(|c| c.trim_end_matches('/') == part)
    })
}

/// Every agent file in a folder AmericanAI made: whatever git sees at any
/// depth, and by name (so ignored files and links count too) at the top of
/// the worktree and of the folders around it.
pub async fn agent_files(worktree: &Worktree, own: &OwnFolder) -> ExtResult<Vec<String>> {
    check_repo_config(worktree).await?;
    let mut found = Vec::new();
    // What git sees, then what it ignores (a run can write `.gitignore`);
    // folders ignored as a whole, such as installed packages, are one entry.
    for more in [
        ["--cached", "--others", "--exclude-standard"].as_slice(),
        &["--others", "--ignored", "--exclude-standard", "--directory"],
    ] {
        let args = [&["ls-files", "-z"][..], more].concat();
        let (out, truncated) = git(worktree, &args, MAX_LIST_BYTES).await?;
        if truncated {
            return Err(ExtAgentError::ProcessControl(
                "the folder holds too many files to check for agent configuration".into(),
            ));
        }
        found.extend(
            out.split('\0')
                .filter(|p| is_agent_file(p))
                .map(|p| worktree.path().join(p).display().to_string()),
        );
    }
    for dir in std::iter::once(worktree.path()).chain(own.around.iter().map(|p| p.as_path())) {
        let entries = std::fs::read_dir(dir).map_err(|e| ExtAgentError::io("listing", e))?;
        for entry in entries {
            let entry = entry.map_err(|e| ExtAgentError::io("listing", e))?;
            if is_agent_file(&entry.file_name().to_string_lossy()) {
                found.push(dir.join(entry.file_name()).display().to_string());
            }
        }
    }
    for f in &mut found {
        *f = f.replace('/', std::path::MAIN_SEPARATOR_STR);
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// Files changed on the worktree's branch since `base` (`git diff
/// --name-only base...HEAD`). `base` must look like a ref, not an option.
pub async fn changed_since(worktree: &Worktree, base: &str) -> ExtResult<Vec<String>> {
    let ok = !base.is_empty()
        && !base.starts_with('-')
        && base.len() <= 200
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | '^' | '~'));
    if !ok {
        return Err(ExtAgentError::InvalidSpec(format!(
            "{base:?} is not a usable base ref"
        )));
    }
    check_repo_config(worktree).await?;
    let range = format!("{base}...HEAD");
    let (out, _) = git(
        worktree,
        &[
            "diff",
            "--no-ext-diff",
            "--ignore-submodules=all",
            "--name-only",
            "-z",
            &range,
        ],
        MAX_STATUS_BYTES,
    )
    .await?;
    Ok(out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}
