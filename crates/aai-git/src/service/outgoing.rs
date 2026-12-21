//! What a push or a pull request sends, for the check on secrets in outgoing
//! data (`aai-tools`, `outgoing`). Reads only.

use super::{GitService, inspect_options, resolve_base};
use crate::error::{GitError, GitResult};
use crate::local::{DiffTarget, Repo};
use crate::policy::{ChangeSet, Rule, SecretExemptions, Stage, evaluate_change};
use crate::service::ConnectedRepo;
use aai_security::KnownSecrets;
use aai_security::outgoing::{STORED_CREDENTIAL, find_outgoing_secrets};
use std::path::Path;
use std::sync::Arc;

/// The credentials stored in the app, for the pushes and pull requests the
/// app makes itself, outside a tool call.
#[async_trait::async_trait]
pub trait StoredCredentials: Send + Sync {
    /// An error refuses the push.
    async fn stored(&self) -> Result<Arc<KnownSecrets>, String>;
}

/// The text of the commits a push would send.
#[derive(Debug, Clone, Default)]
pub struct PushContent {
    /// The commit the branch is at: all of this is about it.
    pub commit: String,
    /// Commit messages, file names and added lines.
    pub checked: String,
    /// Added lines the owner exempted from the repository's secret check
    /// (excluded files, allowlisted lines, or the check is off).
    pub exempt: String,
    /// There was more than could be read.
    pub truncated: bool,
}

impl GitService {
    /// Everything `git push` of `branch` would send that `origin` does not
    /// have, commit by commit.
    pub async fn push_content(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
    ) -> GitResult<PushContent> {
        let git = self.cli.open(workdir).await?;
        let commit = git.rev_parse(&format!("refs/heads/{branch}")).await?;
        content(repo, &git, commit, branch, None).await
    }

    /// Recognise the credentials stored in the app in [`Self::check_leaving`].
    pub fn with_stored_credentials(mut self, from: Arc<dyn StoredCredentials>) -> Self {
        self.credentials = Some(from);
        self
    }

    /// Refuse to publish `commit` with these `texts` (title, description)
    /// when one of them holds a secret. `base` is a commit the host has.
    /// This is For what the app publishes itself,
    /// without a tool call that could be held for a person.
    pub async fn check_leaving(
        &self,
        repo: &ConnectedRepo,
        git: &Repo,
        base: &str,
        commit: &str,
        texts: &[&str],
    ) -> GitResult<()> {
        let known = match &self.credentials {
            Some(from) => from.stored().await.map_err(|e| {
                GitError::Forbidden(format!(
                    "the check for secrets could not run ({e}); nothing was published"
                ))
            })?,
            None => Arc::default(),
        };
        let mut sent = content(repo, git, commit.to_string(), "", Some(base)).await?;
        if sent.truncated {
            return Err(GitError::Forbidden(
                "there is too much in it to check for secrets; nothing was published".into(),
            ));
        }
        for text in texts {
            sent.checked.push_str(text);
            sent.checked.push('\n');
        }
        let kinds = tokio::task::spawn_blocking(move || {
            let mut kinds: Vec<&str> = find_outgoing_secrets(&sent.checked, &known)
                .iter()
                .map(|f| f.kind)
                .collect();
            let exempt = find_outgoing_secrets(&sent.exempt, &known);
            kinds.extend(
                exempt
                    .iter()
                    .map(|f| f.kind)
                    .filter(|k| *k == STORED_CREDENTIAL),
            );
            kinds.sort_unstable();
            kinds.dedup();
            kinds.join(", ").replace('_', " ")
        })
        .await
        .map_err(|e| GitError::Forbidden(format!("the check for secrets failed: {e}")))?;
        if kinds.is_empty() {
            return Ok(());
        }
        Err(GitError::Forbidden(format!(
            "it holds what looks like a secret ({kinds}); nothing was published. Take it out of \
             the change, also out of earlier commits"
        )))
    }

    async fn base_or_work_branch(
        &self,
        repo: &ConnectedRepo,
        base: Option<&str>,
    ) -> GitResult<String> {
        match base {
            Some(b) => Ok(b.to_string()),
            None => self.work_branch(repo).await,
        }
    }

    /// The commits a pull request of `head` into `base` is about: `head`,
    /// and where it left the base. It changes with either.
    pub async fn pull_request_range(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        head: &str,
        base: Option<&str>,
    ) -> GitResult<String> {
        let base = &self.base_or_work_branch(repo, base).await?;
        let git = self.cli.open(workdir).await?;
        let commit = git.rev_parse(&format!("refs/heads/{head}")).await?;
        let into = resolve_base(&git, base).await?;
        let from = git.merge_base(&into, &commit).await?.unwrap_or_default();
        Ok(format!("{base} {from}..{commit}"))
    }

    /// Whether the repository's own rules find a secret between `base` (the
    /// work branch when `None`) and `branch`. They refuse the push or the
    /// pull request for it unless a person allowed it.
    pub async fn rules_find_secret(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> GitResult<bool> {
        let base = &self.base_or_work_branch(repo, base).await?;
        if branch == base.as_str() {
            return Ok(false);
        }
        let git = self.cli.open(workdir).await?;
        let target = DiffTarget::MergeBase {
            base: resolve_base(&git, base).await?,
            head: branch.to_string(),
        };
        let diff = git.diff(&target, &inspect_options()).await?;
        let change = ChangeSet::from_diff(Stage::Push, branch, Some(base.to_string()), &diff);
        Ok(evaluate_change(&repo.policy, &change)
            .violations
            .iter()
            .any(|v| v.rule == Rule::SecretDetected))
    }
}

/// What a push of `commit` to `branch` sends.
async fn content(
    repo: &ConnectedRepo,
    git: &Repo,
    commit: String,
    branch: &str,
    published: Option<&str>,
) -> GitResult<PushContent> {
    let sent = git.unpublished(&commit, published).await?;
    let rules = SecretExemptions::new(&repo.policy.secret_detection);
    let mut out = PushContent {
        commit,
        checked: format!("{branch}\n{}\n", sent.messages),
        exempt: String::new(),
        truncated: sent.truncated,
    };
    let mut in_header = false;
    let mut file_exempt = false;
    for line in sent.patches.lines() {
        // Lines of a file always begin with `+`, `-`, a space or `\\`, so
        // text in a file cannot pretend to be a header.
        if line.starts_with("diff --") {
            in_header = true;
            file_exempt = false;
        } else if line.starts_with("@@") {
            in_header = false;
        } else if in_header {
            if let Some(path) = line.strip_prefix("+++ ") {
                let path = path.trim_end().trim_matches('"');
                let path = path.strip_prefix("b/").unwrap_or(path);
                file_exempt = rules.path(path);
                out.checked.push_str(path);
                out.checked.push('\n');
            }
        } else if let Some(added) = line.strip_prefix('+') {
            // UTF-16 text is every other byte zero.
            let added = added.replace('\0', "");
            let to = if file_exempt || rules.line(&added) {
                &mut out.exempt
            } else {
                &mut out.checked
            };
            to.push_str(&added);
            to.push('\n');
        }
    }
    Ok(out)
}
