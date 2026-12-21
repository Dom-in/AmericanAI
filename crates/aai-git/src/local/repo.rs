//! Typed operations on one working directory (a repository or one of its worktrees).

use super::cli::{Cmd, GitAuth, GitCli, check_ref, refuse_ssh_remote, validate_remote_url};
use super::diff::{ChangedFile, Diff, DiffOptions, DiffTarget, parse_name_status, parse_numstat};
use super::status::{Status, parse_porcelain_v2};
use crate::error::{GitError, GitResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

mod refs;
mod unpublished;

/// Who a commit is attributed to. Each AI employee commits under its own name
/// with a no-reply style address, so history shows which employee did what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

impl Identity {
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
        }
    }

    /// `Ada Lovelace` + `0193…` → `ada-lovelace+0193…@<domain>`. The address is
    /// not deliverable by design; pick a domain you control or a `.invalid` one.
    pub fn no_reply(name: &str, unique: &str, domain: &str) -> Self {
        let slug = crate::pr::slugify(name, 40);
        let local = if slug.is_empty() {
            "employee".to_string()
        } else {
            slug
        };
        Self {
            name: name.to_string(),
            email: format!("{local}+{unique}@{domain}"),
        }
    }

    fn validate(&self) -> GitResult<()> {
        let bad = |s: &str| s.trim().is_empty() || s.contains(['<', '>', '\n', '\r']);
        if bad(&self.name) || bad(&self.email) {
            return Err(GitError::invalid(
                "commit identity needs a non-empty name and email without angle brackets or newlines",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub commit: String,
    pub upstream: Option<String>,
    pub is_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: DateTime<Utc>,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, Default)]
pub struct CloneOptions {
    pub branch: Option<String>,
    /// Shallow clone depth.
    pub depth: Option<u32>,
    pub auth: Option<GitAuth>,
}

#[derive(Debug, Clone, Default)]
pub struct PushOptions {
    pub set_upstream: bool,
    /// Overwrite the remote branch (`--force-with-lease`). Callers must have
    /// checked the repository policy first; the service layer does.
    pub force: bool,
    pub auth: Option<GitAuth>,
}

#[derive(Debug, Clone)]
pub struct MergeOptions {
    /// Always create a merge commit, even when a fast-forward is possible.
    pub no_ff: bool,
    pub message: Option<String>,
    pub identity: Option<Identity>,
    /// On conflict, run `git merge --abort` so the tree is left as it was
    /// (default). When false the conflict markers are left for resolution.
    pub abort_on_conflict: bool,
}

impl Default for MergeOptions {
    fn default() -> Self {
        Self {
            no_ff: false,
            message: None,
            identity: None,
            abort_on_conflict: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MergeOutcome {
    AlreadyUpToDate,
    FastForward {
        head: String,
    },
    Merged {
        commit: String,
    },
    /// The merge could not be completed. Nothing was committed.
    Conflicted {
        files: Vec<String>,
        /// Whether the half-merge was rolled back.
        aborted: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RebaseOutcome {
    Rebased {
        head: String,
    },
    UpToDate,
    /// The rebase stopped on conflicts and was aborted; the branch is unchanged.
    Conflicted {
        files: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: Option<String>,
    /// Short branch name; `None` when detached or bare.
    pub branch: Option<String>,
    pub bare: bool,
    pub locked: bool,
    /// Git considers the entry removable (its directory is gone).
    pub prunable: bool,
}

/// One working directory driven through the git CLI.
#[derive(Debug, Clone)]
pub struct Repo {
    cli: GitCli,
    dir: PathBuf,
}

/// The first folder on the way to `path` (as git lists it) that lies outside
/// `root`, or whose place cannot be told. A link at the end of the path is
/// fine: git stores it as a link, not what it leads to.
fn way_out(
    root: &Path,
    path: &str,
    known: &mut std::collections::HashMap<String, bool>,
) -> Option<String> {
    for (end, _) in path.match_indices('/') {
        let folder = &path[..end];
        let outside = *known.entry(folder.to_string()).or_insert_with(|| {
            let at = root.join(folder);
            // Nothing there: files that were deleted.
            std::fs::symlink_metadata(&at).is_ok()
                && !std::fs::canonicalize(&at).is_ok_and(|p| p.starts_with(root))
        });
        if outside {
            return Some(folder.to_string());
        }
    }
    None
}

impl GitCli {
    /// `git init` in `dir` (created if missing) with the given initial branch.
    pub async fn init(&self, dir: &Path, initial_branch: &str) -> GitResult<Repo> {
        check_ref(initial_branch, "branch")?;
        std::fs::create_dir_all(dir)?;
        self.run(Cmd::new(["init", "--quiet", "--initial-branch", initial_branch]).dir(dir))
            .await?;
        Ok(Repo {
            cli: self.clone(),
            dir: dir.to_path_buf(),
        })
    }

    /// `git init --bare`, e.g. for a local remote.
    pub async fn init_bare(&self, dir: &Path, initial_branch: &str) -> GitResult<Repo> {
        check_ref(initial_branch, "branch")?;
        std::fs::create_dir_all(dir)?;
        self.run(
            Cmd::new([
                "init",
                "--quiet",
                "--bare",
                "--initial-branch",
                initial_branch,
            ])
            .dir(dir),
        )
        .await?;
        Ok(Repo {
            cli: self.clone(),
            dir: dir.to_path_buf(),
        })
    }

    /// Clone `url` into `dest`. Credentials go in `opts.auth`, never in the URL.
    pub async fn clone_repo(&self, url: &str, dest: &Path, opts: &CloneOptions) -> GitResult<Repo> {
        validate_remote_url(url)?;
        refuse_ssh_remote(url)?;
        let mut cmd = Cmd::new(["clone", "--quiet"]);
        if let Some(b) = &opts.branch {
            check_ref(b, "branch")?;
            cmd = cmd.args(["--branch", b.as_str()]);
        }
        if let Some(d) = opts.depth {
            cmd = cmd.args(["--depth".to_string(), d.to_string()]);
        }
        cmd = cmd.arg("--").arg(url).arg(dest).auth(opts.auth.as_ref());
        self.run(cmd).await?;
        Ok(Repo {
            cli: self.clone(),
            dir: dest.to_path_buf(),
        })
    }

    /// A handle on `dir` without checking it (use [`GitCli::open`] to verify).
    pub fn at(&self, dir: &Path) -> Repo {
        Repo {
            cli: self.clone(),
            dir: dir.to_path_buf(),
        }
    }

    /// Open an existing working directory, verifying git recognises it.
    pub async fn open(&self, dir: &Path) -> GitResult<Repo> {
        if !dir.is_dir() {
            return Err(GitError::not_found("repository directory", dir.display()));
        }
        let repo = Repo {
            cli: self.clone(),
            dir: dir.to_path_buf(),
        };
        repo.git(["rev-parse", "--git-dir"]).await?;
        Ok(repo)
    }
}

/// One file of a commit's tree (see [`Repo::ls_tree`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// `100644`, `100755`, `120000` (link) or `160000` (submodule).
    pub mode: String,
    /// `blob` or `commit`.
    pub kind: String,
    pub id: String,
    /// Forward slashes, from the top of the repository.
    pub path: String,
}

impl Repo {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn cli(&self) -> &GitCli {
        &self.cli
    }

    /// A handle on another working directory (e.g. a worktree) of the same installation.
    pub fn at(&self, dir: &Path) -> Repo {
        Repo {
            cli: self.cli.clone(),
            dir: dir.to_path_buf(),
        }
    }

    fn cmd<I, S>(&self, args: I) -> Cmd<'_>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Cmd::new(args).dir(&self.dir)
    }

    async fn git<I, S>(&self, args: I) -> GitResult<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Ok(self.cli.run(self.cmd(args)).await?.text())
    }

    /// The top-level directory of this working tree.
    pub async fn toplevel(&self) -> GitResult<PathBuf> {
        Ok(PathBuf::from(
            self.git(["rev-parse", "--show-toplevel"]).await?.trim(),
        ))
    }

    /// Set the fallback identity in this repository's local config.
    pub async fn set_identity(&self, identity: &Identity) -> GitResult<()> {
        identity.validate()?;
        self.git(["config", "--local", "user.name", identity.name.as_str()])
            .await?;
        self.git(["config", "--local", "user.email", identity.email.as_str()])
            .await?;
        Ok(())
    }

    // ---- inspection -----------------------------------------------------------

    pub async fn status(&self) -> GitResult<Status> {
        let out = self
            .cli
            .run(
                self.cmd([
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "-z",
                    "--untracked-files=all",
                ])
                .env("GIT_OPTIONAL_LOCKS", "0"),
            )
            .await?;
        parse_porcelain_v2(&out.text())
    }

    /// Paths git ignores that are present in the working tree, a whole
    /// ignored folder as one entry ending in `/`. Forward slashes.
    pub async fn ignored(&self) -> GitResult<Vec<String>> {
        let out = self
            .cli
            .run(
                self.cmd([
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ])
                .env("GIT_OPTIONAL_LOCKS", "0"),
            )
            .await?;
        Ok(out
            .text()
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Every file of `commit`'s tree, as stored (no filters, attributes or
    /// index involved): `git ls-tree -r --full-tree`.
    pub async fn ls_tree(&self, commit: &str) -> GitResult<Vec<TreeEntry>> {
        check_ref(commit, "revision")?;
        let out = self
            .git(["ls-tree", "-r", "-z", "--full-tree", commit])
            .await?;
        Ok(out
            .split('\0')
            .filter_map(|record| {
                let (meta, path) = record.split_once('\t')?;
                let mut parts = meta.split(' ');
                Some(TreeEntry {
                    mode: parts.next()?.to_string(),
                    kind: parts.next()?.to_string(),
                    id: parts.next()?.to_string(),
                    path: path.to_string(),
                })
            })
            .collect())
    }

    /// Tracked paths git is told not to look at: `--skip-worktree` (tag `S`)
    /// or `--assume-unchanged` (lower-case tag) in `git ls-files -v`. Edits
    /// to them do not show in `status` or `diff`. Forward slashes.
    pub async fn masked(&self) -> GitResult<Vec<String>> {
        let out = self
            .cli
            .run(
                self.cmd(["ls-files", "-v", "-z"])
                    .env("GIT_OPTIONAL_LOCKS", "0"),
            )
            .await?;
        Ok(out
            .text()
            .split('\0')
            .filter_map(|e| {
                let (tag, path) = e.split_once(' ')?;
                let masked = tag == "S" || tag.chars().any(|c| c.is_ascii_lowercase());
                masked.then(|| path.to_string())
            })
            .collect())
    }

    /// Current branch name, or `None` when HEAD is detached.
    pub async fn current_branch(&self) -> GitResult<Option<String>> {
        let out = self
            .cli
            .run(
                self.cmd(["symbolic-ref", "--short", "-q", "HEAD"])
                    .allow_failure(),
            )
            .await?;
        match out.code {
            Some(0) => Ok(Some(out.trimmed())),
            Some(1) => Ok(None),
            code => Err(GitError::Command {
                command: "symbolic-ref --short -q HEAD".into(),
                code,
                stderr: out.stderr,
            }),
        }
    }

    /// Resolve a revision to a full commit id.
    pub async fn rev_parse(&self, rev: &str) -> GitResult<String> {
        check_ref(rev, "revision")?;
        Ok(self
            .git([
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{rev}^{{commit}}"),
            ])
            .await?
            .trim()
            .to_string())
    }

    pub async fn head_commit(&self) -> GitResult<String> {
        self.rev_parse("HEAD").await
    }

    pub async fn branch_exists(&self, name: &str) -> GitResult<bool> {
        check_ref(name, "branch")?;
        let out = self
            .cli
            .run(
                self.cmd([
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{name}"),
                ])
                .allow_failure(),
            )
            .await?;
        Ok(out.success())
    }

    pub async fn branches(&self) -> GitResult<Vec<Branch>> {
        let out = self
            .git([
                "for-each-ref",
                "--format=%(refname:short)%1f%(objectname)%1f%(upstream:short)%1f%(HEAD)",
                "refs/heads",
            ])
            .await?;
        out.lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split('\x1f').collect();
                if f.len() != 4 {
                    return Err(GitError::Parse(format!("bad branch record {l:?}")));
                }
                Ok(Branch {
                    name: f[0].to_string(),
                    commit: f[1].to_string(),
                    upstream: (!f[2].is_empty()).then(|| f[2].to_string()),
                    is_current: f[3] == "*",
                })
            })
            .collect()
    }

    /// Commits reachable from `range` (a revision or `a..b`), newest first.
    pub async fn log(&self, range: &str, max: usize) -> GitResult<Vec<Commit>> {
        check_ref(range, "revision")?;
        let out = self
            .git([
                "log",
                &format!("--max-count={max}"),
                "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%aI%x1f%s%x1f%b%x1e",
                range,
                "--",
            ])
            .await?;
        out.split('\x1e')
            .map(|r| r.trim_start_matches(['\n', '\r']))
            .filter(|r| !r.is_empty())
            .map(|r| {
                let f: Vec<&str> = r.splitn(7, '\x1f').collect();
                if f.len() != 7 {
                    return Err(GitError::Parse(format!("bad log record {r:?}")));
                }
                let authored_at = DateTime::parse_from_rfc3339(f[4])
                    .map_err(|e| GitError::Parse(format!("commit date {:?}: {e}", f[4])))?
                    .with_timezone(&Utc);
                Ok(Commit {
                    id: f[0].to_string(),
                    parents: f[1].split_whitespace().map(str::to_string).collect(),
                    author_name: f[2].to_string(),
                    author_email: f[3].to_string(),
                    authored_at,
                    subject: f[5].to_string(),
                    body: f[6].trim_end().to_string(),
                })
            })
            .collect()
    }

    /// Best common ancestor, or `None` for unrelated histories.
    pub async fn merge_base(&self, a: &str, b: &str) -> GitResult<Option<String>> {
        check_ref(a, "revision")?;
        check_ref(b, "revision")?;
        let out = self
            .cli
            .run(self.cmd(["merge-base", a, b]).allow_failure())
            .await?;
        match out.code {
            Some(0) => Ok(Some(out.trimmed())),
            Some(1) => Ok(None),
            code => Err(GitError::Command {
                command: format!("merge-base {a} {b}"),
                code,
                stderr: out.stderr,
            }),
        }
    }

    fn target_args(target: &DiffTarget) -> GitResult<Vec<String>> {
        Ok(match target {
            DiffTarget::WorkingTree => vec![],
            DiffTarget::Staged => vec!["--cached".into()],
            DiffTarget::Against(rev) => {
                check_ref(rev, "revision")?;
                vec![rev.clone()]
            }
            DiffTarget::MergeBase { base, head } => {
                check_ref(base, "revision")?;
                check_ref(head, "revision")?;
                vec![format!("{base}...{head}")]
            }
            DiffTarget::Between { from, to } => {
                check_ref(from, "revision")?;
                check_ref(to, "revision")?;
                vec![from.clone(), to.clone()]
            }
        })
    }

    /// Stat plus patch for `target`. The patch is cut at `opts.max_patch_bytes`.
    pub async fn diff(&self, target: &DiffTarget, opts: &DiffOptions) -> GitResult<Diff> {
        let range = Self::target_args(target)?;
        let base = |extra: &[&str]| {
            let mut c = self.cmd(["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"]);
            c = c.args(extra).args(&range).arg("--").args(&opts.paths);
            c
        };
        let stat = parse_numstat(&self.cli.run(base(&["--numstat", "-z"])).await?.text())?;
        if opts.stat_only {
            return Ok(Diff {
                stat,
                patch: String::new(),
                patch_truncated: false,
            });
        }
        let context = format!("-U{}", opts.context_lines);
        let out = self
            .cli
            .run(base(&[context.as_str()]).max_stdout(opts.max_patch_bytes))
            .await?;
        Ok(Diff {
            stat,
            patch: out.text(),
            patch_truncated: out.truncated,
        })
    }

    /// Paths changed for `target`.
    pub async fn changed_files_in(&self, target: &DiffTarget) -> GitResult<Vec<ChangedFile>> {
        let range = Self::target_args(target)?;
        let out = self
            .cli
            .run(
                self.cmd([
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-M",
                    "--name-status",
                    "-z",
                ])
                .args(&range)
                .arg("--"),
            )
            .await?;
        parse_name_status(&out.text())
    }

    /// What `head` changed since it diverged from `base` (`base...head`):
    /// changes made on `base` after the fork point are not attributed to `head`.
    pub async fn changed_files(&self, base: &str, head: &str) -> GitResult<Vec<ChangedFile>> {
        self.changed_files_in(&DiffTarget::MergeBase {
            base: base.to_string(),
            head: head.to_string(),
        })
        .await
    }

    // ---- branches -------------------------------------------------------------

    /// Create a branch at `start` (default HEAD) without switching to it.
    pub async fn create_branch(&self, name: &str, start: Option<&str>) -> GitResult<()> {
        check_ref(name, "branch")?;
        let mut cmd = self.cmd(["branch", "--no-track", name]);
        if let Some(s) = start {
            check_ref(s, "revision")?;
            cmd = cmd.arg(s);
        }
        self.cli.run(cmd).await?;
        Ok(())
    }

    pub async fn switch(&self, name: &str) -> GitResult<()> {
        check_ref(name, "branch")?;
        self.git(["switch", "--quiet", name]).await?;
        Ok(())
    }

    /// Create a branch at `start` (default HEAD) and switch to it.
    pub async fn create_and_switch(&self, name: &str, start: Option<&str>) -> GitResult<()> {
        check_ref(name, "branch")?;
        let mut cmd = self.cmd(["switch", "--quiet", "--no-track", "-c", name]);
        if let Some(s) = start {
            check_ref(s, "revision")?;
            cmd = cmd.arg(s);
        }
        self.cli.run(cmd).await?;
        Ok(())
    }

    /// Delete a local branch. Without `force`, git refuses unmerged branches.
    pub async fn delete_branch(&self, name: &str, force: bool) -> GitResult<()> {
        check_ref(name, "branch")?;
        self.git(["branch", if force { "-D" } else { "-d" }, name])
            .await?;
        Ok(())
    }

    // ---- staging and committing -----------------------------------------------

    /// Stage specific paths (relative to this working directory).
    pub async fn add<P: AsRef<Path>>(&self, paths: &[P]) -> GitResult<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut cmd = self.cmd(["add", "--"]);
        for p in paths {
            cmd = cmd.arg(p.as_ref());
        }
        self.cli.run(cmd).await?;
        Ok(())
    }

    /// Stage every change, including deletions and untracked files.
    pub async fn add_all(&self) -> GitResult<()> {
        self.git(["add", "--all"]).await?;
        Ok(())
    }

    /// [`Repo::add_all`] without the files behind a link or Windows junction
    /// that leads out of the working tree: git follows a junction and would
    /// store them as the tree's own. Returns the links that were left out,
    /// with forward slashes. What was staged behind
    /// them before is unstaged; what is already committed is not looked at.
    pub async fn add_all_inside(&self) -> GitResult<Vec<String>> {
        let left_out = self.ways_out().await?;
        if left_out.is_empty() {
            self.add_all().await?;
            return Ok(Vec::new());
        }
        self.stage_without(self.cmd(["add", "--all", "--", "."]), &left_out)
            .await?;
        Ok(left_out.into_iter().collect())
    }

    /// [`Repo::add`] with the care of [`Repo::add_all_inside`]: nothing
    /// behind a link that leads out of the working tree is staged, or stays
    /// staged. With no `paths` only what was staged before is looked at.
    pub async fn add_inside(&self, paths: &[String]) -> GitResult<Vec<String>> {
        let mut left_out = self.ways_out().await?;
        let root = std::fs::canonicalize(&self.dir)?;
        let mut known = std::collections::HashMap::new();
        let mut inside = Vec::new();
        for p in paths {
            // With the slash the path itself is looked at too, and not only
            // the folders on the way to it. The disk is asked, so another
            // spelling of the same name makes no difference.
            match way_out(&root, &format!("{}/", p.trim_end_matches('/')), &mut known) {
                Some(out) => {
                    left_out.insert(out);
                }
                None => inside.push(p),
            }
        }
        if inside.is_empty() {
            self.unstage_literal(&left_out).await?;
        } else {
            let mut add = self.cmd(["add", "--"]);
            for p in inside {
                add = add.arg(p);
            }
            self.stage_without(add, &left_out).await?;
        }
        Ok(left_out.into_iter().collect())
    }

    /// The links that lead out of the working tree and have changed files
    /// behind them.
    async fn ways_out(&self) -> GitResult<BTreeSet<String>> {
        let root = std::fs::canonicalize(&self.dir)?;
        let mut known = std::collections::HashMap::new();
        Ok(self
            .status()
            .await?
            .entries
            .iter()
            .filter_map(|e| way_out(&root, &e.path, &mut known))
            .collect())
    }

    async fn stage_without(&self, mut add: Cmd<'_'>, left_out: &BTreeSet<String>) -> GitResult<()> {
        for p in left_out {
            add = add.arg(format!(":(exclude,literal){p}"));
        }
        self.cli.run(add).await?;
        self.unstage_literal(left_out).await
    }

    async fn unstage_literal(&self, paths: &BTreeSet<String>) -> GitResult<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut reset = self.cmd(["reset", "--quiet", "--"]);
        for p in paths {
            reset = reset.arg(format!(":(literal){p}"));
        }
        self.cli.run(reset).await?;
        Ok(())
    }

    /// Remove paths from the index, keeping the files (`git restore --staged`).
    pub async fn unstage<P: AsRef<Path>>(&self, paths: &[P]) -> GitResult<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut cmd = self.cmd(["reset", "--quiet", "--"]);
        for p in paths {
            cmd = cmd.arg(p.as_ref());
        }
        self.cli.run(cmd).await?;
        Ok(())
    }

    /// Take paths out of version control, keeping the files on disk
    /// (`git rm --cached`). Paths git does not know are ignored.
    pub async fn forget<P: AsRef<Path>>(&self, paths: &[P]) -> GitResult<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut cmd = self.cmd(["rm", "--cached", "--force", "--quiet", "--ignore-unmatch"]);
        cmd = cmd.arg("--");
        for p in paths {
            // Literal: a file name may hold `*` or `[`.
            let mut spec = std::ffi::OsString::from(":(literal)");
            spec.push(p.as_ref());
            cmd = cmd.arg(spec);
        }
        self.cli.run(cmd).await?;
        Ok(())
    }

    /// Point the current branch and the index at `commit` and leave every
    /// file on disk as it is (`git reset --mixed`).
    pub async fn reset_to(&self, commit: &str) -> GitResult<()> {
        check_ref(commit, "revision")?;
        self.git(["reset", "--mixed", "--quiet", commit, "--"])
            .await?;
        Ok(())
    }

    /// The bytes of a file as git stored them ([`TreeEntry::id`]), without
    /// filters or line-ending changes. More than `max` bytes is an error.
    pub async fn blob(&self, id: &str, max: usize) -> GitResult<Vec<u8>> {
        check_ref(id, "object")?;
        let out = self
            .cli
            .run(self.cmd(["cat-file", "blob", id]).max_stdout(max))
            .await?;
        if out.truncated {
            return Err(GitError::invalid(format!(
                "a file is larger than {max} bytes"
            )));
        }
        Ok(out.stdout)
    }

    /// Move the current branch to `commit`, leaving the index and the files
    /// as they are (`git reset --soft`).
    pub async fn soft_reset(&self, commit: &str) -> GitResult<()> {
        check_ref(commit, "revision")?;
        self.git(["reset", "--quiet", "--soft", commit]).await?;
        Ok(())
    }

    /// Commit what is staged, authored and committed by `identity`. Returns the commit id.
    pub async fn commit(&self, message: &str, identity: &Identity) -> GitResult<String> {
        identity.validate()?;
        if message.trim().is_empty() {
            return Err(GitError::invalid("commit message is empty"));
        }
        let staged = self
            .cli
            .run(
                self.cmd(["diff", "--cached", "--quiet", "--no-ext-diff"])
                    .allow_failure(),
            )
            .await?;
        if staged.success() {
            return Err(GitError::invalid("nothing staged to commit"));
        }
        self.cli
            .run(with_identity(
                self.cmd([
                    "commit",
                    "--quiet",
                    "--no-verify",
                    "--no-gpg-sign",
                    "-m",
                    message,
                ]),
                identity,
            ))
            .await?;
        self.head_commit().await
    }

    // ---- remotes --------------------------------------------------------------

    pub async fn add_remote(&self, name: &str, url: &str) -> GitResult<()> {
        check_ref(name, "remote")?;
        validate_remote_url(url)?;
        refuse_ssh_remote(url)?;
        self.git(["remote", "add", name, url]).await?;
        Ok(())
    }

    /// Every address a push to `name` goes to, as git resolves them.
    pub async fn push_urls(&self, name: &str) -> GitResult<Vec<String>> {
        check_ref(name, "remote")?;
        let out = self
            .git(["remote", "get-url", "--push", "--all", name])
            .await?;
        Ok(out.trim().lines().map(str::to_string).collect())
    }

    pub async fn remote_url(&self, name: &str) -> GitResult<Option<String>> {
        check_ref(name, "remote")?;
        let out = self
            .cli
            .run(self.cmd(["remote", "get-url", name]).allow_failure())
            .await?;
        Ok(out.success().then(|| out.trimmed()))
    }

    /// The commit `refs/heads/<branch>` names on `url`, as the remote itself
    /// reports it; `None` when it has no such branch.
    pub async fn ls_remote_branch(
        &self,
        url: &str,
        branch: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<Option<String>> {
        check_ref(url, "remote")?;
        check_ref(branch, "branch")?;
        let wanted = format!("refs/heads/{branch}");
        let out = self
            .cli
            .run(
                self.cmd(["ls-remote", "--quiet", url, wanted.as_str()])
                    .auth(auth),
            )
            .await?;
        Ok(String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
            let (id, name) = l.split_once('\t')?;
            (name == wanted).then(|| id.to_string())
        }))
    }

    /// Fetch `branch` from `remote` into the ref `into` (forced), and
    /// nothing else: no tags, no `FETCH_HEAD`, no remote-tracking refs.
    pub async fn fetch_branch(
        &self,
        remote: &str,
        branch: &str,
        into: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<()> {
        check_ref(remote, "remote")?;
        check_ref(branch, "branch")?;
        check_ref(into, "ref")?;
        let refspec = format!("+refs/heads/{branch}:{into}");
        self.cli
            .run(
                self.cmd([
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--no-write-fetch-head",
                    remote,
                    refspec.as_str(),
                ])
                .auth(auth),
            )
            .await?;
        Ok(())
    }

    /// Fetch from `remote`, pruning deleted remote branches.
    pub async fn fetch(&self, remote: &str, auth: Option<&GitAuth>) -> GitResult<()> {
        check_ref(remote, "remote")?;
        self.cli
            .run(
                self.cmd([
                    "fetch",
                    "--quiet",
                    "--prune",
                    "--no-recurse-submodules",
                    remote,
                ])
                .auth(auth),
            )
            .await?;
        Ok(())
    }

    /// Push `branch` to the same-named branch on `remote`.
    ///
    /// Never forces unless `opts.force` is set, and then only with
    /// `--force-with-lease` so work pushed by someone else is not destroyed.
    pub async fn push(&self, remote: &str, branch: &str, opts: &PushOptions) -> GitResult<()> {
        self.push_leased(remote, branch, opts, None).await
    }

    /// Force-push `branch` only if the remote branch is still exactly at
    /// `expected` (`--force-with-lease=refs/heads/<branch>:<expected>` plus
    /// `--force-if-includes`). Unlike a bare `--force-with-lease`, a fetch
    /// between deciding and pushing cannot widen the lease to commits the
    /// caller never saw. A moved remote is [`GitError::PushRejected`].
    pub async fn push_with_lease(
        &self,
        remote: &str,
        branch: &str,
        expected: &str,
        opts: &PushOptions,
    ) -> GitResult<()> {
        let hex = expected.len() >= 40 && expected.bytes().all(|b| b.is_ascii_hexdigit());
        if !hex {
            return Err(GitError::invalid("the lease must be a full commit id"));
        }
        self.push_leased(remote, branch, opts, Some(expected)).await
    }

    async fn push_leased(
        &self,
        remote: &str,
        branch: &str,
        opts: &PushOptions,
        lease: Option<&str>,
    ) -> GitResult<()> {
        check_ref(remote, "remote")?;
        check_ref(branch, "branch")?;
        let mut cmd = self.cmd(["push", "--quiet", "--porcelain", "--no-verify"]);
        if opts.set_upstream {
            cmd = cmd.arg("--set-upstream");
        }
        if let Some(expected) = lease {
            cmd = cmd
                .arg(format!("--force-with-lease=refs/heads/{branch}:{expected}"))
                .arg("--force-if-includes");
        } else if opts.force {
            cmd = cmd.arg("--force-with-lease");
        }
        cmd = cmd
            .arg(remote)
            .arg(format!("refs/heads/{branch}:refs/heads/{branch}"))
            .auth(opts.auth.as_ref())
            .allow_failure();
        let out = self.cli.run(cmd).await?;
        if out.success() {
            return Ok(());
        }
        let all = format!("{}\n{}", out.text(), out.stderr);
        if all.contains("[rejected]")
            || all.contains("[remote rejected]")
            || all.contains("non-fast-forward")
            || all.contains("stale info")
        {
            let reason = all
                .lines()
                .find(|l| l.contains("rejected"))
                .unwrap_or("rejected by remote")
                .trim()
                .to_string();
            return Err(GitError::PushRejected(reason));
        }
        Err(GitError::Command {
            command: format!("push {remote} {branch}"),
            code: out.code,
            stderr: out.stderr,
        })
    }

    // ---- integration ----------------------------------------------------------

    async fn unmerged_files(&self) -> GitResult<Vec<String>> {
        let out = self
            .git(["diff", "--name-only", "--diff-filter=U", "-z"])
            .await?;
        Ok(out
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Merge `branch` into the current branch.
    ///
    /// A conflict is reported as [`MergeOutcome::Conflicted`] with the affected
    /// files - never as a silent half-merge.
    pub async fn merge(&self, branch: &str, opts: &MergeOptions) -> GitResult<MergeOutcome> {
        check_ref(branch, "revision")?;
        let before = self.head_commit().await?;
        let mut cmd = self.cmd(["merge", "--quiet", "--no-verify", "--no-gpg-sign"]);
        if opts.no_ff {
            cmd = cmd.arg("--no-ff");
        }
        cmd = match &opts.message {
            Some(m) => cmd.args(["-m", m.as_str()]),
            None => cmd.arg("--no-edit"),
        };
        cmd = cmd.arg(branch).allow_failure();
        if let Some(id) = &opts.identity {
            id.validate()?;
            cmd = with_identity(cmd, id);
        }
        let out = self.cli.run(cmd).await?;
        if !out.success() {
            let files = self.unmerged_files().await?;
            if files.is_empty() {
                return Err(GitError::Command {
                    command: format!("merge {branch}"),
                    code: out.code,
                    stderr: out.stderr,
                });
            }
            if opts.abort_on_conflict {
                self.git(["merge", "--abort"]).await?;
            }
            return Ok(MergeOutcome::Conflicted {
                files,
                aborted: opts.abort_on_conflict,
            });
        }
        let after = self.head_commit().await?;
        if after == before {
            return Ok(MergeOutcome::AlreadyUpToDate);
        }
        let parents = self
            .git(["rev-list", "--parents", "-n", "1", "HEAD"])
            .await?;
        if parents.split_whitespace().count() > 2 {
            Ok(MergeOutcome::Merged { commit: after })
        } else {
            Ok(MergeOutcome::FastForward { head: after })
        }
    }

    /// Rebase the current branch onto `onto`. On conflict the rebase is aborted
    /// and the conflicting files are returned; the branch is left untouched.
    pub async fn rebase(&self, onto: &str, identity: &Identity) -> GitResult<RebaseOutcome> {
        check_ref(onto, "revision")?;
        identity.validate()?;
        let before = self.head_commit().await?;
        let cmd = self
            .cmd(["rebase", "--quiet", "--no-verify", "--no-gpg-sign", onto])
            .env("GIT_COMMITTER_NAME", &identity.name)
            .env("GIT_COMMITTER_EMAIL", &identity.email)
            .allow_failure();
        let out = self.cli.run(cmd).await?;
        if !out.success() {
            let files = self.unmerged_files().await?;
            // Abort whether or not conflicts were found: a stopped rebase must not linger.
            let abort = self
                .cli
                .run(self.cmd(["rebase", "--abort"]).allow_failure())
                .await?;
            if files.is_empty() || !abort.success() {
                let stderr = if abort.success() {
                    out.stderr
                } else {
                    format!("{}\nrebase --abort: {}", out.stderr, abort.stderr)
                };
                return Err(GitError::Command {
                    command: format!("rebase {onto}"),
                    code: out.code,
                    stderr,
                });
            }
            return Ok(RebaseOutcome::Conflicted { files });
        }
        let after = self.head_commit().await?;
        Ok(if after == before {
            RebaseOutcome::UpToDate
        } else {
            RebaseOutcome::Rebased { head: after }
        })
    }

    // ---- worktrees ------------------------------------------------------------

    /// `git worktree add -b <branch> <path> <base>`: a new directory on a new branch.
    pub async fn worktree_add(&self, path: &Path, branch: &str, base: &str) -> GitResult<()> {
        check_ref(branch, "branch")?;
        check_ref(base, "revision")?;
        self.cli
            .run(
                self.cmd(["worktree", "add", "--quiet", "-b", branch])
                    .arg(path)
                    .arg(base),
            )
            .await?;
        Ok(())
    }

    /// `git worktree add <path> <branch>`: a new directory on a branch that
    /// exists. Git refuses when another worktree has it checked out.
    pub async fn worktree_add_existing(&self, path: &Path, branch: &str) -> GitResult<()> {
        check_ref(branch, "branch")?;
        self.cli
            .run(
                self.cmd(["worktree", "add", "--quiet"])
                    .arg(path)
                    .arg(branch),
            )
            .await?;
        Ok(())
    }

    pub async fn worktree_list(&self) -> GitResult<Vec<WorktreeInfo>> {
        let out = self.git(["worktree", "list", "--porcelain", "-z"]).await?;
        let mut list = Vec::new();
        let mut cur: Option<WorktreeInfo> = None;
        for field in out.split('\0') {
            if field.is_empty() {
                if let Some(w) = cur.take() {
                    list.push(w);
                }
                continue;
            }
            let (key, value) = field.split_once(' ').unwrap_or((field, ""));
            if key == "worktree" {
                if let Some(w) = cur.take() {
                    list.push(w);
                }
                cur = Some(WorktreeInfo {
                    path: PathBuf::from(value),
                    head: None,
                    branch: None,
                    bare: false,
                    locked: false,
                    prunable: false,
                });
                continue;
            }
            let Some(w) = cur.as_mut() else {
                return Err(GitError::Parse(format!(
                    "worktree attribute {field:?} before any worktree"
                )));
            };
            match key {
                "HEAD" => w.head = Some(value.to_string()),
                "branch" => {
                    w.branch = Some(
                        value
                            .strip_prefix("refs/heads/")
                            .unwrap_or(value)
                            .to_string(),
                    )
                }
                "bare" => w.bare = true,
                "locked" => w.locked = true,
                "prunable" => w.prunable = true,
                _ => {}
            }
        }
        if let Some(w) = cur {
            list.push(w);
        }
        Ok(list)
    }

    /// Remove a worktree directory. Without `force`, git refuses when it has
    /// uncommitted changes, so unfinished work is not destroyed silently.
    pub async fn worktree_remove(&self, path: &Path, force: bool) -> GitResult<()> {
        let mut cmd = self.cmd(["worktree", "remove"]);
        if force {
            cmd = cmd.arg("--force");
        }
        self.cli.run(cmd.arg(path)).await?;
        Ok(())
    }

    /// Drop administrative entries for worktrees whose directory no longer exists.
    pub async fn worktree_prune(&self) -> GitResult<()> {
        self.git(["worktree", "prune"]).await?;
        Ok(())
    }
}

fn with_identity<'a>(cmd: Cmd<'a>, id: &Identity) -> Cmd<'a> {
    cmd.env("GIT_AUTHOR_NAME", &id.name)
        .env("GIT_AUTHOR_EMAIL", &id.email)
        .env("GIT_COMMITTER_NAME", &id.name)
        .env("GIT_COMMITTER_EMAIL", &id.email)
}
