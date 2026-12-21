//! Ref listing and remote ref changes used by repository sync: remote
//! branch names, pushing one ref to another name, and deleting a remote
//! branch. None of these force: a push that is not a fast-forward is
//! [`GitError::PushRejected`].

use super::Repo;
use crate::error::{GitError, GitResult};
use crate::local::cli::{GitAuth, check_ref};

/// Most names [`Repo::remote_branches`] returns.
const MAX_REMOTE_BRANCHES: usize = 5000;

impl Repo {
    /// Branch names under `refs/remotes/<remote>/`, sorted, without the
    /// symbolic `HEAD`. Read from the local ref store (run `fetch` first);
    /// no network.
    pub async fn remote_branches(&self, remote: &str) -> GitResult<Vec<String>> {
        check_ref(remote, "remote")?;
        let prefix = format!("refs/remotes/{remote}/");
        let out = self
            .git([
                "for-each-ref",
                "--format=%(refname)",
                "--sort=refname",
                &prefix,
            ])
            .await?;
        Ok(out
            .lines()
            .filter_map(|l| l.trim().strip_prefix(&prefix))
            .filter(|b| !b.is_empty() && *b != "HEAD")
            .take(MAX_REMOTE_BRANCHES)
            .map(str::to_string)
            .collect())
    }

    /// Push exactly `commit` to `branch` on `origin` and track it. Never
    /// forced.
    pub(crate) async fn push_commit(
        &self,
        commit: &str,
        branch: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<()> {
        self.push_refspec("origin", commit, branch, auth).await?;
        // `--set-upstream` works for a branch only. The push is done; without
        // tracking, only the "ahead of origin" display is missing.
        let track = self.cmd([
            "branch",
            "--quiet",
            &format!("--set-upstream-to=origin/{branch}"),
            branch,
        ]);
        if let Err(e) = self.cli.run(track).await {
            tracing::warn!(branch, error = %e, "the pushed branch could not be set to track origin");
        }
        Ok(())
    }

    /// Push revision `src` to `refs/heads/<dst>` on `remote` without
    /// checking anything out (e.g. fast-forward a fork's work branch from
    /// `upstream/<work>`). Never forced.
    pub async fn push_refspec(
        &self,
        remote: &str,
        src: &str,
        dst: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<()> {
        check_ref(remote, "remote")?;
        check_ref(src, "revision")?;
        check_ref(dst, "branch")?;
        if src.contains(':') || src.starts_with('+') {
            return Err(GitError::invalid(format!("invalid revision name: {src:?}")));
        }
        let refspec = format!("{src}:refs/heads/{dst}");
        self.run_push(
            remote,
            &[refspec.as_str()],
            auth,
            &format!("push {remote} {dst}"),
        )
        .await
    }

    /// Delete `refs/heads/<branch>` on `remote`. Callers decide whether the
    /// branch may be deleted (see `GitService::delete_remote_branch`).
    pub async fn delete_remote_branch(
        &self,
        remote: &str,
        branch: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<()> {
        check_ref(remote, "remote")?;
        check_ref(branch, "branch")?;
        let refspec = format!(":refs/heads/{branch}");
        self.run_push(
            remote,
            &[refspec.as_str()],
            auth,
            &format!("push --delete {remote} {branch}"),
        )
        .await
    }

    async fn run_push(
        &self,
        remote: &str,
        refspecs: &[&str],
        auth: Option<&GitAuth>,
        label: &str,
    ) -> GitResult<()> {
        let cmd = self
            .cmd(["push", "--quiet", "--porcelain", "--no-verify", remote])
            .args(refspecs)
            .auth(auth)
            .allow_failure();
        let out = self.cli.run(cmd).await?;
        if out.success() {
            return Ok(());
        }
        let all = format!("{}\n{}", out.text(), out.stderr);
        if all.contains("[rejected]")
            || all.contains("[remote rejected]")
            || all.contains("non-fast-forward")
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
            command: label.to_string(),
            code: out.code,
            stderr: out.stderr,
        })
    }
}
