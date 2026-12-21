//! Calls repository sync needs on top of the enforced push path: pushes
//! compared with a named PR base (a work branch such as `dev`), deleting an
//! agent's remote branch after an approved cleanup, and retargeting a PR.

use super::GitService;
use crate::accounts::ConnectedRepo;
use crate::error::{GitError, GitResult};
use crate::local::check_branch_name;
use crate::policy::PolicyReport;
use crate::provider::PullRequest;
use std::path::Path;

impl GitService {
    /// [`push`](Self::push), with the outgoing change compared against
    /// `base_branch` (the branch the PR goes into) instead of the default
    /// branch. With a work branch such as `dev`, comparing with `main` would
    /// count every commit of `dev` as this branch's change.
    pub async fn push_onto(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        base_branch: &str,
        force: bool,
    ) -> GitResult<PolicyReport> {
        self.push_checked(repo, workdir, branch, base_branch, force, None, None)
            .await
    }

    /// [`push_with_lease`](Self::push_with_lease) compared against `base_branch`.
    pub async fn push_with_lease_onto(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        base_branch: &str,
        expected: &str,
    ) -> GitResult<PolicyReport> {
        self.push_checked(
            repo,
            workdir,
            branch,
            base_branch,
            true,
            Some(expected),
            None,
        )
        .await
    }

    /// Remote branch names of `remote` in the repository's local clone, from
    /// its remote-tracking refs (fetch first). No network.
    pub async fn remote_branches(
        &self,
        repo: &ConnectedRepo,
        remote: &str,
    ) -> GitResult<Vec<String>> {
        let dir = repo
            .local_path
            .as_ref()
            .ok_or_else(|| GitError::invalid(format!("{} has no local clone", repo.full_name())))?;
        self.cli.open(dir).await?.remote_branches(remote).await
    }

    /// Delete `branch` on `origin`. Refused for the default branch and for
    /// branches the repository policy protects; callers must also have the
    /// owner's approval (repository sync deletes only approved stale agent
    /// branches).
    pub async fn delete_remote_branch(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
    ) -> GitResult<()> {
        check_branch_name(branch)?;
        if branch == repo.default_branch {
            return Err(GitError::invalid("the default branch is never deleted"));
        }
        if repo.policy.is_protected(branch) {
            return Err(GitError::Forbidden(format!(
                "'{branch}' is protected by the repository policy"
            )));
        }
        let auth = self.git_auth(repo).await?;
        self.cli
            .open(workdir)
            .await?
            .delete_remote_branch("origin", branch, auth.as_ref())
            .await
    }

    /// Change the branch open PR `number` targets to `base`.
    pub async fn update_pull_request_base(
        &self,
        repo: &ConnectedRepo,
        number: u64,
        base: &str,
    ) -> GitResult<PullRequest> {
        check_branch_name(base)?;
        self.provider(repo)
            .await?
            .update_pull_request_base(&repo.repo_ref(), number, base)
            .await
    }
}
