//! Turning a finished work folder into a pull request: the app commits what
//! was left in it, and pushes the task's own branch and opens (or updates)
//! the pull request into the owner's work branch.
//!
//! A work folder shares its clone's git settings with whatever worked in it,
//! so nothing here trusts them: addresses come from the app's own records,
//! and what is pushed is a commit the app made, named by its id. Pushes are
//! never forced, and nothing is ever merged.

use super::{GitService, PullRequestOpened, inspect_options};
use crate::accounts::ConnectedRepo;
use crate::error::{GitError, GitResult};
use crate::local::{DiffTarget, FileStat, GitAuth, Identity, Repo, check_branch_name};
use crate::policy::{ChangeSet, PolicyReport, Stage, check_push, evaluate_change};
use crate::pr::{BranchLink, Proposal, ProposalFile, TracePrState};
use crate::provider::{NewPullRequest, PullQuery, PullRequest, PullState, RepoRef, StateFilter};
use std::path::Path;

/// Most files kept with a prepared pull request, for showing.
const MAX_FILES: usize = 500;

/// Where a repository's pull requests go, from the owner's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishTarget {
    /// The branch the owner chose to work on.
    pub base_branch: String,
    /// Fork mode: the repository the pull request is opened on.
    pub upstream: Option<RepoRef>,
}

pub struct FinishedWork<'a> {
    pub workdir: &'a Path,
    /// The task's own branch, from the app's record of the work folder.
    pub branch: &'a str,
    pub message: &'a str,
    pub identity: &'a Identity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedWork {
    pub commit: String,
    pub files: Vec<ProposalFile>,
    /// Links that lead out of the work folder; nothing behind them is in it.
    pub left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkOutcome {
    /// Nothing differs from the work branch.
    Nothing {
        left_out: Vec<String>,
    },
    Committed(CollectedWork),
    /// The repository's rules (secrets, blocked files, limits) refuse the
    /// change. The files stay in the work folder, uncommitted.
    Refused {
        report: PolicyReport,
        files: Vec<ProposalFile>,
        base_commit: String,
    },
}

/// Asked right before each step that reaches the host, so an emergency
/// stop or a withdrawn permission takes effect halfway.
#[async_trait::async_trait]
pub trait PublishGuard: Send + Sync {
    async fn still_allowed(&self) -> GitResult<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub number: u64,
    pub url: String,
    /// `false` when an open pull request got the new commit.
    pub opened: bool,
}

/// The two places a publication talks to.
struct Hosts {
    push_url: String,
    base_url: String,
    auth: Option<GitAuth>,
}

impl GitService {
    /// Commit everything in the work folder on the task's own branch, as one
    /// commit by `identity`. Commits an outside agent made itself are folded
    /// into it: they carry the owner's private git name and address, and an
    /// earlier one could hold something the final files no longer do.
    pub async fn collect_work(
        &self,
        repo: &ConnectedRepo,
        work: &FinishedWork<'_>,
        target: &PublishTarget,
    ) -> GitResult<WorkOutcome> {
        self.require_own_branch(repo, work.branch, &target.base_branch)?;
        let folder = self.cli.open(work.workdir).await?;
        if folder.current_branch().await?.as_deref() != Some(work.branch) {
            return Err(GitError::Conflict(format!(
                "the work folder is no longer on its own branch '{}'",
                work.branch
            )));
        }
        let hosts = self.hosts(repo, target).await?;
        let base = fetched_base(&folder, &hosts, target, work.branch).await?;
        let head = folder.head_commit().await?;
        let on_host = remote_head(&folder, &hosts, work.branch).await?;
        let anchor = match &on_host {
            Some(theirs) => {
                if folder.merge_base(theirs, &head).await?.as_deref() != Some(theirs.as_str()) {
                    return Err(GitError::Conflict(format!(
                        "the branch '{}' was changed on the host since this work started",
                        work.branch
                    )));
                }
                theirs.clone()
            }
            None => folder.merge_base(&base, &head).await?.ok_or_else(|| {
                GitError::Conflict(format!(
                    "'{}' shares no history with '{}'",
                    work.branch, target.base_branch
                ))
            })?,
        };
        folder.soft_reset(&anchor).await?;
        let left_out = folder.add_all_inside().await?;
        let staged = folder
            .diff(&DiffTarget::Staged, &inspect_options())
            .await?
            .stat;
        let commit = if staged.is_empty() {
            anchor
        } else {
            match self
                .commit(repo, work.workdir, work.message, work.identity)
                .await
            {
                Ok(done) => done.commit,
                Err(GitError::PolicyDenied { report, .. }) => {
                    return Ok(WorkOutcome::Refused {
                        report: *report,
                        files: files(&staged),
                        base_commit: base,
                    });
                }
                Err(e) => return Err(e),
            }
        };
        let (report, stat) = self
            .inspect(repo, &folder, &base, &commit, work.branch, target)
            .await?;
        if stat.is_empty() {
            return Ok(WorkOutcome::Nothing { left_out });
        }
        if !report.allowed {
            return Ok(WorkOutcome::Refused {
                report,
                files: files(&stat),
                base_commit: base,
            });
        }
        Ok(WorkOutcome::Committed(CollectedWork {
            commit,
            files: files(&stat),
            left_out,
        }))
    }

    /// Push the proposal's commit to the task's own branch and open its pull
    /// request, or update the one already open. After a pull request was
    /// closed on the host, `again` (a person's click) opens a new one.
    pub async fn publish(
        &self,
        repo: &ConnectedRepo,
        proposal: &Proposal,
        target: &PublishTarget,
        guard: &dyn PublishGuard,
        again: bool,
    ) -> GitResult<Published> {
        let branch = proposal.branch.as_str();
        let commit = proposal.head_commit.as_str();
        self.require_own_branch(repo, branch, &target.base_branch)?;
        let clone = repo
            .local_path
            .as_ref()
            .ok_or_else(|| GitError::invalid(format!("{} has no local clone", repo.full_name())))?;
        let clone = self.cli.open(clone).await?;
        let hosts = self.hosts(repo, target).await?;
        let base = fetched_base(&clone, &hosts, target, branch).await?;
        // Everything this sends, before any of it does: the commits that are
        // not in the work branch, the branch name, the title and the text.
        // Before the rules, which would name a secret in other words.
        let texts = [branch, &proposal.title, &proposal.body];
        self.check_leaving(repo, &clone, &base, commit, &texts)
            .await?;
        // The rules may have changed since it was prepared.
        let (report, stat) = self
            .inspect(repo, &clone, &base, commit, branch, target)
            .await?;
        if !report.allowed {
            return Err(GitError::PolicyDenied {
                operation: "pull request",
                report: Box::new(report),
            });
        }
        if stat.is_empty() {
            return Err(GitError::invalid(format!(
                "nothing in it differs from '{}' any more",
                target.base_branch
            )));
        }
        let provider = self.provider(repo).await?;
        let at = target.upstream.clone().unwrap_or_else(|| repo.repo_ref());
        let mut open = None;
        if let Some(number) = proposal.pr_number {
            let known = provider.get_pull_request(&at, number).await?;
            if known.state == PullState::Open {
                open = Some(known);
            } else if known.state == PullState::Closed && !again {
                return Err(GitError::Conflict(format!(
                    "pull request #{number} was closed on the host; it is not opened again by itself"
                )));
            }
        }

        guard.still_allowed().await?;
        clone
            .push_refspec(&hosts.push_url, commit, branch, hosts.auth.as_ref())
            .await?;

        let head = match &target.upstream {
            Some(_) => format!("{}:{branch}", repo.owner),
            None => branch.to_string(),
        };
        if open.is_none() {
            // Opened before a stop or a lost connection, or by a person.
            open = provider
                .list_pull_requests(
                    &at,
                    &PullQuery {
                        state: StateFilter::Open,
                        head: Some(head.clone()),
                        base: Some(target.base_branch.clone()),
                        ..PullQuery::default()
                    },
                )
                .await?
                .items
                .into_iter()
                .find(|pr| pr.state == PullState::Open && pr.head_ref == branch);
        }
        let opened = open.is_none();
        let pr = match open {
            Some(pr) => pr,
            None => {
                guard.still_allowed().await?;
                let new = NewPullRequest {
                    title: proposal.title.clone(),
                    body: proposal.body.clone(),
                    head,
                    base: target.base_branch.clone(),
                    draft: false,
                    labels: Vec::new(),
                    reviewers: Vec::new(),
                };
                provider.create_pull_request(&at, &new).await?
            }
        };
        self.record_published(repo, proposal, target, &pr, opened)
            .await?;
        Ok(Published {
            number: pr.number,
            url: pr.html_url,
            opened,
        })
    }

    async fn record_published(
        &self,
        repo: &ConnectedRepo,
        proposal: &Proposal,
        target: &PublishTarget,
        pr: &PullRequest,
        opened: bool,
    ) -> GitResult<()> {
        self.proposals
            .opened(proposal.id, &proposal.head_commit, pr.number, &pr.html_url)
            .await?;
        // CI watch, comments and merge tracking look a recorded number up in
        // the connected repository; a fork's pull request lives in another.
        if target.upstream.is_some() {
            return Ok(());
        }
        let link = BranchLink {
            task_id: proposal.task_id,
            employee_id: proposal.employee_id,
            issue_number: None,
            base_branch: Some(target.base_branch.clone()),
        };
        self.trace
            .link_branch(repo.id, &proposal.branch, &link)
            .await?;
        self.trace
            .set_pull_request(
                repo.id,
                &proposal.branch,
                Some(pr.number),
                Some(&pr.html_url),
                TracePrState::Open,
            )
            .await?;
        if opened {
            self.notify_pull_request_opened(PullRequestOpened {
                repository_id: repo.id,
                number: pr.number,
                head: proposal.branch.clone(),
                base: target.base_branch.clone(),
                employee_id: proposal.employee_id,
                task_id: proposal.task_id,
            });
        }
        Ok(())
    }

    /// Only ever a branch of its own: not the work branch, not the default
    /// branch, and no protected one, even where direct pushes are allowed.
    fn require_own_branch(&self, repo: &ConnectedRepo, branch: &str, base: &str) -> GitResult<()> {
        check_branch_name(branch)?;
        check_branch_name(base)?;
        if branch == base || branch == repo.default_branch || repo.policy.is_protected(branch) {
            return Err(GitError::Forbidden(format!(
                "'{branch}' is not a branch of the task's own; finished work is never pushed to it"
            )));
        }
        let gate = check_push(&repo.policy, branch, false);
        if !gate.allowed {
            return Err(GitError::PolicyDenied {
                operation: "push",
                report: Box::new(gate),
            });
        }
        Ok(())
    }

    /// Where the work branch lives: the repository's own address, or that of
    /// the original repository for a fork. `None` without an account.
    pub async fn base_address(
        &self,
        repo: &ConnectedRepo,
        target: &PublishTarget,
    ) -> GitResult<Option<(String, Option<GitAuth>)>> {
        if repo.account_id.is_none() {
            return Ok(None);
        }
        let hosts = self.hosts(repo, target).await?;
        Ok(Some((hosts.base_url, hosts.auth)))
    }

    async fn hosts(&self, repo: &ConnectedRepo, target: &PublishTarget) -> GitResult<Hosts> {
        let (push_url, auth) = self.host_address(repo).await?.ok_or_else(|| {
            GitError::invalid(format!(
                "{} is connected without an account, so it has no pull requests",
                repo.full_name()
            ))
        })?;
        let base_url = match &target.upstream {
            None => push_url.clone(),
            Some(up) => {
                self.provider(repo)
                    .await?
                    .get_repository(up)
                    .await?
                    .clone_url
            }
        };
        Ok(Hosts {
            push_url,
            base_url,
            auth,
        })
    }

    /// The repository's rules on everything `commit` adds to `base`, as both
    /// a push and a pull request.
    async fn inspect(
        &self,
        repo: &ConnectedRepo,
        git: &Repo,
        base: &str,
        commit: &str,
        branch: &str,
        target: &PublishTarget,
    ) -> GitResult<(PolicyReport, Vec<FileStat>)> {
        let diff = git
            .diff(
                &DiffTarget::MergeBase {
                    base: base.to_string(),
                    head: commit.to_string(),
                },
                &inspect_options(),
            )
            .await?;
        let into = Some(target.base_branch.clone());
        let push = evaluate_change(
            &repo.policy,
            &ChangeSet::from_diff(Stage::Push, branch, into.clone(), &diff),
        );
        let report = if push.allowed {
            evaluate_change(
                &repo.policy,
                &ChangeSet::from_diff(Stage::PullRequest, branch, into, &diff),
            )
        } else {
            push
        };
        Ok((report, diff.stat))
    }
}

/// The work branch as its host has it now, fetched into a ref of the app's own.
async fn fetched_base(
    git: &Repo,
    hosts: &Hosts,
    target: &PublishTarget,
    branch: &str,
) -> GitResult<String> {
    fetched(
        git,
        &hosts.base_url,
        &target.base_branch,
        &format!("refs/aai/publish-base/{branch}"),
        hosts.auth.as_ref(),
    )
    .await?
    .ok_or_else(|| {
        GitError::invalid(format!(
            "the repository has no branch '{}'",
            target.base_branch
        ))
    })
}

async fn remote_head(git: &Repo, hosts: &Hosts, branch: &str) -> GitResult<Option<String>> {
    fetched(
        git,
        &hosts.push_url,
        branch,
        &format!("refs/aai/publish-head/{branch}"),
        hosts.auth.as_ref(),
    )
    .await
}

async fn fetched(
    git: &Repo,
    url: &str,
    branch: &str,
    into: &str,
    auth: Option<&GitAuth>,
) -> GitResult<Option<String>> {
    if git.ls_remote_branch(url, branch, auth).await?.is_none() {
        return Ok(None);
    }
    git.fetch_branch(url, branch, into, auth).await?;
    Ok(Some(git.rev_parse(into).await?))
}

pub(super) fn files(stat: &[FileStat]) -> Vec<ProposalFile> {
    stat.iter()
        .take(MAX_FILES)
        .map(|f| ProposalFile {
            path: f.path.clone(),
            added: f.added,
            deleted: f.deleted,
        })
        .collect()
}
