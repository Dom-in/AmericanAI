//! Change detection and remote refs.
//!
//! [`FetchProbe`] runs `git fetch <remote>` in the repository's local clone
//! through aai-git (credentials go through aai-git's credential handling,
//! never into URLs, arguments or logs). The fetch refreshes the
//! remote-tracking refs every agent worktree of the clone shares; heads and
//! branch lists are then read locally from those refs, with no network.

use crate::error::clip;
use aai_git::{ConnectedRepo, GitError, GitService, Repo};
use async_trait::async_trait;
use std::collections::BTreeSet;
use std::path::Path;

/// A failed check, classified for back-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// The credential was refused or is missing. Repeated, this stops polling.
    Auth(String),
    /// Anything else (network, timeout, missing branch): back off and retry.
    Failed(String),
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auth(m) => write!(f, "authentication failed: {m}"),
            Self::Failed(m) => f.write_str(m),
        }
    }
}

#[async_trait]
pub trait BaseProbe: Send + Sync {
    /// Refresh the clone's remote-tracking refs for each of `remotes`.
    async fn fetch(&self, repo: &ConnectedRepo, remotes: &[String]) -> Result<(), ProbeError>;
}

/// The default probe: `git fetch` in the local clone.
#[derive(Clone)]
pub struct FetchProbe {
    git: GitService,
}

impl FetchProbe {
    pub fn new(git: GitService) -> Self {
        Self { git }
    }
}

const AUTH_MARKERS: [&str; 9] = [
    "authentication failed",
    "could not read username",
    "could not read password",
    "terminal prompts disabled",
    "access denied",
    "invalid username or password",
    "returned error: 401",
    "returned error: 403",
    "permission denied (publickey",
];

/// Sort a git/provider error into "credential problem" or "try again later".
pub fn classify(e: &GitError) -> ProbeError {
    let msg = clip(&e.to_string(), 500);
    match e {
        GitError::Auth(_) | GitError::MissingCredential(_) | GitError::Forbidden(_) => {
            ProbeError::Auth(msg)
        }
        GitError::Command { stderr, .. } => {
            let lower = stderr.to_ascii_lowercase();
            if AUTH_MARKERS.iter().any(|m| lower.contains(m)) {
                ProbeError::Auth(msg)
            } else {
                ProbeError::Failed(msg)
            }
        }
        _ => ProbeError::Failed(msg),
    }
}

#[async_trait]
impl BaseProbe for FetchProbe {
    async fn fetch(&self, repo: &ConnectedRepo, remotes: &[String]) -> Result<(), ProbeError> {
        let dir = repo.local_path.as_ref().ok_or_else(|| {
            ProbeError::Failed(format!("{} has no local clone", repo.full_name()))
        })?;
        let local = self.git.cli().open(dir).await.map_err(|e| classify(&e))?;
        let auth = self.git.git_auth(repo).await.map_err(|e| classify(&e))?;
        for remote in remotes {
            local
                .fetch(remote, auth.as_ref())
                .await
                .map_err(|e| classify(&e))?;
        }
        Ok(())
    }
}

/// `refs/remotes/<remote>/<branch>`, or `None` when the ref does not exist.
/// Only "no such ref" (a failed `rev-parse`) maps to `None`; git being
/// unavailable or timing out is an error.
pub async fn remote_head(
    repo: &Repo,
    remote: &str,
    branch: &str,
) -> Result<Option<String>, GitError> {
    match repo
        .rev_parse(&format!("refs/remotes/{remote}/{branch}"))
        .await
    {
        Ok(sha) => Ok(Some(sha)),
        Err(GitError::Command { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Branch names under `refs/remotes/<remote>/` in the clone at `clone_dir`,
/// for the work-branch dropdown, read from the ref store after a fetch
/// (loose refs and `packed-refs`). Names git could not have written are
/// skipped. At most `cap` names, sorted.
///
/// aai-git has no public "list remote branches" call; this reads the ref
/// store directly. See WIRING.md for the API that should replace it.
pub fn remote_branches(clone_dir: &Path, remote: &str, cap: usize) -> std::io::Result<Vec<String>> {
    let git_dir = clone_dir.join(".git");
    let mut names = BTreeSet::new();
    let loose = git_dir.join("refs").join("remotes").join(remote);
    if loose.is_dir() {
        walk(&loose, String::new(), &mut names, cap, 0)?;
    }
    let packed = git_dir.join("packed-refs");
    if packed.is_file() {
        let prefix = format!("refs/remotes/{remote}/");
        for line in std::fs::read_to_string(&packed)?.lines() {
            if let Some((_, name)) = line.split_once(' ')
                && let Some(branch) = name.strip_prefix(&prefix)
                && names.len() < cap
            {
                names.insert(branch.to_string());
            }
        }
    }
    names.remove("HEAD");
    Ok(names
        .into_iter()
        .filter(|n| crate::branches::is_git_safe(n))
        .collect())
}

fn walk(
    dir: &Path,
    prefix: String,
    out: &mut BTreeSet<String>,
    cap: usize,
    depth: usize,
) -> std::io::Result<()> {
    if depth > 16 {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), full, out, cap, depth + 1)?;
        } else if kind.is_file() && out.len() < cap {
            out.insert(full);
        }
    }
    Ok(())
}
