//! What a push or a pull request sends, for the check on secrets in outgoing
//! data (`aai-tools`, `outgoing`). Reads only.

use super::{GitService, inspect_options, resolve_base};
use crate::error::GitResult;
use crate::local::DiffTarget;
use crate::policy::{ChangeSet, Rule, SecretExemptions, Stage, evaluate_change};
use crate::service::ConnectedRepo;
use std::path::Path;

/// The text of the commits a push would send.
#[derive(Debug, Clone, Default)]
pub struct PushContent {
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
        let sent = git.unpublished(branch).await?;
        let rules = SecretExemptions::new(&repo.policy.secret_detection);
        let mut out = PushContent {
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

    /// Whether the repository's own rules find a secret between `base` (the
    /// default branch when `None`) and `branch`. They refuse the push or the
    /// pull request for it unless a person allowed it.
    pub async fn rules_find_secret(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        base: Option<&str>,
    ) -> GitResult<bool> {
        let base = base.unwrap_or(&repo.default_branch);
        if branch == base {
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
