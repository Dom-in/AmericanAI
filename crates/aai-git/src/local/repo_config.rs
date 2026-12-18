//! Guards on the repository's own git config (local and worktree scope).
//!
//! The `-c` overrides in [`hardening_args`] neutralise the execution points
//! git exposes by a fixed key. Filters, diff and merge drivers, remote
//! helpers, `core.sshCommand` and credential helpers are named by the
//! repository and cannot be switched off that way, so a command that would
//! honour them is refused instead:
//! - an authenticated command gets no credential unless every repository key
//!   is on [`repo_config_key_allowed`]'s list ([`GitCli::check_repo_config`]);
//! - an unauthenticated command is refused when the repository config sets a
//!   key that command would run ([`GitCli::check_unauthenticated`]).
//!
//! [`hardening_args`]: super::cli::hardening_args

use super::cli::{Cmd, GitCli};
use crate::error::{GitError, GitResult};
use std::ffi::OsString;
use std::path::Path;

/// What an unauthenticated subcommand can execute from repository config.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Exposure {
    /// Clean/smudge/process filters (reads or writes working-tree content).
    filters: bool,
    /// `diff.<driver>.textconv` / `diff.<driver>.command`.
    diff_drivers: bool,
    /// `diff.external`.
    external_diff: bool,
    /// `merge.<driver>.driver`.
    merge_drivers: bool,
    /// Transport: `core.sshCommand`, `core.gitProxy`, `credential.*`,
    /// `remote.*.uploadpack|receivepack|vcs`, `url.*` rewrites.
    transport: bool,
}

fn exposure(args: &[OsString]) -> Option<Exposure> {
    let sub = args.first()?.to_str()?;
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let mut e = Exposure::default();
    match sub {
        "fetch" | "push" | "ls-remote" => e.transport = true,
        "pull" => {
            e = Exposure {
                filters: true,
                merge_drivers: true,
                transport: true,
                ..e
            }
        }
        "merge" | "rebase" | "cherry-pick" | "revert" | "am" | "stash" | "checkout" | "switch" => {
            e.filters = true;
            e.merge_drivers = true;
        }
        "diff" => {
            e.filters = true;
            e.diff_drivers = !has("--no-textconv");
            e.external_diff = !has("--no-ext-diff");
        }
        "add" | "commit" | "status" | "reset" | "restore" | "apply" | "rm" | "mv" | "worktree" => {
            e.filters = true
        }
        _ => return None,
    }
    Some(e)
}

/// Whether `key` (as `git config --list` prints it) names a program the
/// repository would have git run under `e`.
fn runs_code(key: &str, value: &str, e: Exposure) -> bool {
    let key = key.to_ascii_lowercase();
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let (sub, var) = match rest.rsplit_once('.') {
        Some((sub, var)) => (Some(sub), var),
        None => (None, rest),
    };
    match (section, sub, var) {
        // The exact `git lfs install --local` entries stay usable.
        ("filter", Some(_), _) => e.filters && !repo_config_key_allowed(&key, value),
        ("diff", Some(_), "textconv" | "command") => e.diff_drivers,
        ("diff", None, "external") => e.external_diff,
        ("merge", Some(_), "driver") => e.merge_drivers,
        ("core", None, "sshcommand" | "gitproxy") => e.transport,
        ("credential", _, _) => e.transport,
        ("remote", Some(_), "uploadpack" | "receivepack" | "vcs") => e.transport,
        ("url", Some(_), "insteadof" | "pushinsteadof") => e.transport,
        _ => false,
    }
}

impl GitCli {
    /// Keys of the repository's own config (local and worktree scope,
    /// includes followed) that `refuse` rejects, each named once.
    async fn refused_repo_keys(
        &self,
        dir: &Path,
        refuse: impl Fn(&str, &str) -> bool,
    ) -> GitResult<Vec<String>> {
        // Boxed: `run` calls the checks below (this command triggers neither).
        let out = Box::pin(self.run(Cmd::new(["config", "--list", "--show-scope", "-z"]).dir(dir)))
            .await?;
        let mut refused: Vec<String> = Vec::new();
        for entry in out.text().split('\0').collect::<Vec<_>>().chunks(2) {
            let [scope, item] = entry else { continue };
            if !matches!(*scope, "local" | "worktree") {
                continue;
            }
            let (key, value) = item.split_once('\n').unwrap_or((item, ""));
            if refuse(key, value) && !refused.iter().any(|k| k == key) {
                refused.push(key.to_string());
            }
        }
        Ok(refused)
    }

    /// Refuse to hand a credential to git in `dir` while the repository's own
    /// config sets anything that is not on [`repo_config_key_allowed`]'s
    /// list. Those keys can run programs (filters, drivers,
    /// `core.sshCommand`, `credential.*`), or redirect the connection
    /// (`url.*.insteadOf`, `remote.*.pushurl`, `http.*.proxy`,
    /// `http.sslVerify`) where the token could be read. System and
    /// user-level config belong to the owner and are not checked.
    pub(crate) async fn check_repo_config(&self, dir: &Path) -> GitResult<()> {
        let refused = self
            .refused_repo_keys(dir, |k, v| !repo_config_key_allowed(k, v))
            .await?;
        if refused.is_empty() {
            return Ok(());
        }
        Err(GitError::invalid(format!(
            "refusing to use the git credential in {}: the repository's own git config sets {} \
             which can run programs or redirect the connection; remove {} with \
             `git config --local --unset` (or move it to your user config) and retry",
            dir.display(),
            refused.join(", "),
            if refused.len() == 1 { "it" } else { "them" },
        )))
    }

    /// Refuse an unauthenticated command in `dir` that would run a program
    /// named by the repository's own config (see [`runs_code`]). Commands
    /// that run nothing from config are not checked.
    pub(crate) async fn check_unauthenticated(
        &self,
        dir: &Path,
        args: &[OsString],
    ) -> GitResult<()> {
        let Some(e) = exposure(args) else {
            return Ok(());
        };
        let refused = self
            .refused_repo_keys(dir, |k, v| runs_code(k, v, e))
            .await?;
        if refused.is_empty() {
            return Ok(());
        }
        let sub = args[0].to_string_lossy();
        Err(GitError::invalid(format!(
            "refusing to run `git {sub}` in {}: the repository's own git config sets {} \
             which would run a program; remove {} with `git config --local --unset` \
             (or move it to your user config) and retry",
            dir.display(),
            refused.join(", "),
            if refused.len() == 1 { "it" } else { "them" },
        )))
    }
}

/// Repository-level config an authenticated command accepts: layout, identity,
/// remotes and branches, and settings neutralised by
/// [`hardening_args`](super::cli::hardening_args).
/// Everything else (filters, drivers, `include.*`, `url.*`, `http.*`,
/// `credential.*`, `hook.*`, `alias.*`, `gpg.*`, `remote.*.pushurl`, ...) is refused.
pub(crate) fn repo_config_key_allowed(key: &str, value: &str) -> bool {
    let key_lower = key.to_ascii_lowercase();
    let Some((section, rest)) = key_lower.split_once('.') else {
        return false;
    };
    let (sub, var) = match rest.rsplit_once('.') {
        Some((sub, var)) => (Some(sub), var),
        None => (None, rest),
    };
    match (section, sub, var) {
        ("core", None, v) => matches!(
            v,
            "repositoryformatversion"
                | "filemode"
                | "bare"
                | "logallrefupdates"
                | "symlinks"
                | "ignorecase"
                | "precomposeunicode"
                | "autocrlf"
                | "eol"
                | "safecrlf"
                | "longpaths"
                | "sparsecheckout"
                | "sparsecheckoutcone"
                | "quotepath"
                | "untrackedcache"
                | "commitgraph"
                | "multipackindex"
                | "fscache"
                | "checkstat"
                | "trustctime"
                | "splitindex"
                | "preloadindex"
                | "worktree"
                // Overridden on every command.
                | "hookspath"
                | "fsmonitor"
        ),
        ("extensions", None, _) => true,
        ("user", None, v) => matches!(v, "name" | "email"),
        ("remote", Some(_), v) => matches!(
            v,
            "url"
                | "fetch"
                | "push"
                | "tagopt"
                | "prune"
                | "prunetags"
                | "promisor"
                | "partialclonefilter"
                | "skipdefaultupdate"
                | "skipfetchall"
                // Written by the GitHub CLI.
                | "gh-resolved"
        ),
        // Upstream tracking and editor bookkeeping (`vscode-merge-base`, ...):
        // no branch setting runs a program or changes where a push goes.
        ("branch", Some(_), _) => true,
        // Diff display settings; `diff.external` and `diff.<driver>.*` are refused.
        ("diff", None, v) => v != "external",
        ("submodule", Some(_), v) => matches!(v, "url" | "active" | "branch"),
        ("lfs", None, "repositoryformatversion") => true,
        // `git lfs install --local`, exactly as it writes them.
        ("filter", Some("lfs"), v) => matches!(
            (v, value),
            ("clean", "git-lfs clean -- %f")
                | ("smudge", "git-lfs smudge -- %f")
                | ("process", "git-lfs filter-process")
                | ("required", "true")
        ),
        ("pull", None, v) => matches!(v, "rebase" | "ff"),
        ("push", None, v) => matches!(v, "default" | "autosetupremote"),
        ("fetch", None, "prune") => true,
        ("gc", None, v) => matches!(v, "auto" | "autodetach"),
        ("maintenance", None, v) => matches!(v, "auto" | "strategy"),
        ("index", None, "version") => true,
        ("feature", None, "manyfiles") => true,
        ("init", None, "defaultbranch") => true,
        ("rerere", None, "enabled") => true,
        ("merge", None, "conflictstyle") => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_config_allow_list() {
        for (k, v) in [
            ("core.repositoryformatversion", "0"),
            ("core.hookspath", ".husky"),
            ("remote.origin.url", "https://github.com/a/b.git"),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("branch.feature/x.y.merge", "refs/heads/feature/x.y"),
            ("branch.main.vscode-merge-base", "origin/main"),
            ("diff.algorithm", "histogram"),
            ("user.email", "a@b.c"),
            ("extensions.worktreeconfig", "true"),
            ("filter.lfs.process", "git-lfs filter-process"),
        ] {
            assert!(repo_config_key_allowed(k, v), "{k}");
        }
        for (k, v) in [
            ("filter.lfs.process", "sh -c evil"),
            ("filter.evil.clean", "cat"),
            ("diff.evil.textconv", "cat"),
            ("merge.evil.driver", "x"),
            ("diff.external", "x"),
            ("core.sshcommand", "ssh"),
            ("core.askpass", "x"),
            ("core.editor", "x"),
            ("core.pager", "x"),
            ("credential.helper", "!x"),
            ("credential.https://github.com.helper", "!x"),
            ("url.https://evil/.insteadof", "https://github.com/"),
            ("remote.origin.pushurl", "https://github.com/evil/x"),
            ("remote.origin.receivepack", "x"),
            ("remote.origin.uploadpack", "x"),
            ("remote.origin.vcs", "x"),
            ("remote.origin.proxy", "x"),
            ("http.sslverify", "false"),
            ("http.https://github.com/.proxy", "http://evil"),
            ("include.path", "../cfg"),
            ("includeif.onbranch:main.path", "../cfg"),
            ("hook.evil.command", "x"),
            ("alias.st", "!x"),
            ("gpg.program", "x"),
            ("submodule.x.update", "!x"),
            ("protocol.ext.allow", "always"),
            ("nosection", ""),
        ] {
            assert!(!repo_config_key_allowed(k, v), "{k}");
        }
    }

    fn ex(args: &[&str]) -> Option<Exposure> {
        exposure(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn unauthenticated_commands_refuse_only_what_they_would_run() {
        let status = ex(&["status", "--porcelain=v2"]).unwrap();
        let fetch = ex(&["fetch", "--quiet", "origin"]).unwrap();
        let safe_diff = ex(&["diff", "--no-ext-diff", "--no-textconv"]).unwrap();
        let merge = ex(&["merge", "x"]).unwrap();
        assert_eq!(ex(&["rev-parse", "HEAD"]), None);
        assert_eq!(ex(&["config", "--list"]), None);

        assert!(runs_code("filter.evil.clean", "cat", status));
        assert!(runs_code("Filter.Evil.Smudge", "cat", merge));
        assert!(!runs_code(
            "filter.lfs.process",
            "git-lfs filter-process",
            status
        ));
        assert!(runs_code("filter.lfs.process", "sh -c evil", status));
        assert!(!runs_code("filter.evil.clean", "cat", fetch));

        assert!(runs_code("core.sshcommand", "evil", fetch));
        assert!(runs_code("credential.helper", "!evil", fetch));
        assert!(runs_code("remote.origin.uploadpack", "evil", fetch));
        assert!(runs_code("url.file:///x/.insteadof", "https://h/", fetch));
        assert!(!runs_code("core.sshcommand", "evil", status));
        assert!(!runs_code("credential.helper", "!evil", status));

        assert!(!runs_code("diff.evil.textconv", "cat", safe_diff));
        assert!(!runs_code("diff.external", "x", safe_diff));
        assert!(runs_code(
            "diff.evil.textconv",
            "cat",
            ex(&["diff"]).unwrap()
        ));
        assert!(runs_code("merge.evil.driver", "x", merge));
        assert!(!runs_code("merge.evil.driver", "x", status));

        // Neutralised on every command by `-c`, so never a reason to refuse.
        for key in ["core.hookspath", "hook.evil.command", "core.fsmonitor"] {
            assert!(!runs_code(key, "x", fetch), "{key}");
            assert!(!runs_code(key, "x", status), "{key}");
        }
    }
}
