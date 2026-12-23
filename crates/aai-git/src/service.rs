//! Service layer: where policy is enforced.
//!
//! Agents do not call [`crate::local::Repo::commit`] or the provider directly.
//! They go through [`GitService`], which evaluates the repository policy
//! before every commit, push and pull request, refuses what the policy
//! forbids, applies the repository's pull-request mode, gates merging on
//! [`MergeReadiness`], and writes the traceability records.

use crate::accounts::{AccountStore, AuthKind, ConnectedRepo, GitAccount, RepoStore};
use crate::error::{GitError, GitResult};
use crate::ids::{GitAccountId, RepositoryId};
use crate::local::check_branch_name;
use crate::local::{DiffOptions, DiffTarget, GitAuth, GitCli, Identity, PushOptions, Repo};
use crate::policy::{ChangeSet, PolicyReport, RepoPolicy, Stage, check_push, evaluate_change};
use crate::pr::{
    BranchLink, MergeInputs, MergeReadiness, NewProposal, PrMode, ProposalState, ProposalStore,
    TemplateVars, Templates, TracePrState, TraceStore, merge_readiness,
};
use crate::provider::{
    GitProvider, MergeRequest, MergeStrategy, NewPullRequest, NewRelease, Page, ProviderFactory,
    ProviderKind, PullRequest, Release, RepoQuery, Repository,
};
use crate::token::TokenStore;
use aai_core::id::{CompanyId, ProjectId};
use aai_storage::Db;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod access;
mod events;
mod merge_state;
mod outgoing;
mod publish;
mod sync_ops;
mod work_branch;

pub use access::{
    AccountAccess, CLASSIC_TOKENS_PAGE, NEEDED_RIGHTS, NEW_TOKEN_PAGE, ReachableRepository,
    RightCheck, RightState, TOKENS_PAGE, TokenKind, TokenRight,
};
pub use events::PullRequestOpened;
pub use outgoing::{PushContent, StoredCredentials};
pub use publish::{
    CollectedWork, FinishedWork, PublishGuard, PublishTarget, Published, WorkOutcome,
};
pub use work_branch::WorkBranches;

/// A new provider connection. The token is moved into the token store and never persisted elsewhere.
#[derive(Clone)]
pub struct NewGitAccount {
    pub provider: ProviderKind,
    pub display_name: String,
    /// API base URL for self-hosted installations; `None` for the hosted service.
    pub base_url: Option<String>,
    pub token: String,
}

impl std::fmt::Debug for NewGitAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewGitAccount")
            .field("provider", &self.provider)
            .field("display_name", &self.display_name)
            .field("base_url", &self.base_url)
            .field("token", &"***")
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct NewConnectedRepo {
    pub account_id: Option<GitAccountId>,
    /// `None`: the project's company, or the only one there is.
    pub company_id: Option<CompanyId>,
    pub project_id: Option<ProjectId>,
    pub owner: String,
    pub name: String,
    /// Looked up from the provider when `None` and an account is given.
    pub default_branch: Option<String>,
    pub local_path: Option<PathBuf>,
    pub pr_mode: PrMode,
    pub merge_strategy: MergeStrategy,
    pub policy: RepoPolicy,
    pub templates: Templates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitResult {
    pub commit: String,
    pub branch: String,
    /// The (allowed) policy report, including warnings.
    pub report: PolicyReport,
}

#[derive(Debug, Clone)]
pub struct PullRequestRequest {
    /// Working directory holding the head branch (a worktree, or the main clone).
    pub workdir: PathBuf,
    pub head: String,
    /// Target branch; the repository's default branch when `None`.
    pub base: Option<String>,
    pub vars: TemplateVars,
    pub draft: bool,
    pub labels: Vec<String>,
    pub reviewers: Vec<String>,
}

/// A pull request description ready for a human to open (Manual mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestDraft {
    pub title: String,
    pub body: String,
    pub head: String,
    pub base: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullRequestOutcome {
    /// Manual mode: nothing was created on the provider.
    Prepared {
        draft: PullRequestDraft,
        report: PolicyReport,
    },
    /// AutoPr / AutoMerge: the pull request exists.
    Opened {
        pull_request: Box<PullRequest>,
        report: PolicyReport,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoMergeOutcome {
    /// Requirements do not hold; nothing was merged.
    NotReady(MergeReadiness),
    Merged {
        sha: Option<String>,
        readiness: MergeReadiness,
    },
}

/// Everything gathered to decide a merge, for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAssessment {
    pub readiness: MergeReadiness,
    pub pull_request: PullRequest,
    pub report: PolicyReport,
}

#[derive(Clone)]
pub struct GitService {
    accounts: AccountStore,
    repos: RepoStore,
    trace: TraceStore,
    proposals: ProposalStore,
    tokens: Arc<dyn TokenStore>,
    providers: Arc<dyn ProviderFactory>,
    cli: GitCli,
    pr_opened: tokio::sync::broadcast::Sender<PullRequestOpened>,
    work_branches: Arc<std::sync::OnceLock<Arc<dyn WorkBranches>>>,
    credentials: Option<Arc<dyn StoredCredentials>>,
}

impl GitService {
    pub fn new(
        db: &Db,
        tokens: Arc<dyn TokenStore>,
        providers: Arc<dyn ProviderFactory>,
        cli: GitCli,
    ) -> Self {
        let pool = db.pool().clone();
        Self {
            accounts: AccountStore::new(pool.clone()),
            repos: RepoStore::new(pool.clone()),
            trace: TraceStore::new(pool.clone()),
            proposals: ProposalStore::new(pool),
            tokens,
            providers,
            cli,
            pr_opened: events::channel(),
            work_branches: Arc::default(),
            credentials: None,
        }
    }

    pub fn trace(&self) -> &TraceStore {
        &self.trace
    }

    /// The pull requests prepared for finished work.
    pub fn proposals(&self) -> &ProposalStore {
        &self.proposals
    }

    pub fn cli(&self) -> &GitCli {
        &self.cli
    }

    // ---- accounts ---------------------------------------------------------------

    /// Store the token, verify it against the provider and persist the account.
    /// If verification fails nothing is kept.
    pub async fn connect_account(&self, new: NewGitAccount) -> GitResult<GitAccount> {
        if !new.provider.is_implemented() {
            return Err(GitError::Unsupported(format!(
                "{:?} is not implemented yet; only GitHub and Forgejo are",
                new.provider
            )));
        }
        if new.token.trim().is_empty() {
            return Err(GitError::MissingCredential(
                "an access token is required".into(),
            ));
        }
        let now = aai_core::now();
        let mut account = GitAccount {
            id: GitAccountId::new(),
            provider: new.provider,
            display_name: new.display_name.trim().to_string(),
            auth_kind: AuthKind::PersonalAccessToken,
            base_url: match new.provider {
                // One spelling per instance, whatever was typed.
                ProviderKind::Forgejo => Some(crate::provider::forgejo_api_base(
                    new.base_url.as_deref().unwrap_or_default(),
                )?),
                _ => new
                    .base_url
                    .map(|u| u.trim().trim_end_matches('/').to_string())
                    .filter(|u| !u.is_empty()),
            },
            login: None,
            has_token: true,
            enabled: true,
            created_at: now,
            updated_at: now,
        };
        self.tokens.set(&account.token_ref(), new.token.trim())?;
        let verified = async {
            let user = self
                .providers
                .provider_for(&account)?
                .authenticated_user()
                .await?;
            if account.display_name.is_empty() {
                // One GitHub login can need several tokens (a fine-grained
                // one covers a single owner), so later ones are numbered.
                let same = self
                    .accounts
                    .list()
                    .await?
                    .iter()
                    .filter(|a| {
                        a.base_url == account.base_url
                            && a.login.as_deref() == Some(user.login.as_str())
                    })
                    .count();
                account.display_name = match same {
                    0 => user.login.clone(),
                    n => format!("{} {}", user.login, n + 1),
                };
            }
            account.login = Some(user.login);
            self.accounts.insert(&account).await?;
            Ok::<_, GitError>(())
        };
        if let Err(e) = verified.await {
            // Leave no orphaned credential behind. If that fails too, say so.
            return Err(match self.tokens.delete(&account.token_ref()) {
                Ok(()) => e,
                Err(cleanup) => GitError::TokenStore(format!(
                    "{e}; additionally the stored token could not be removed: {cleanup}"
                )),
            });
        }
        Ok(account)
    }

    /// Replace an account's token after verifying the new one. Until it is
    /// verified, everything keeps using the old one. A token of a different
    /// login is refused: the connected repositories belong to this one.
    ///
    /// `provider` is the provider the token was entered for. A token for an
    /// account of another provider is refused before anything is sent: a
    /// GitHub token must never reach a Forgejo server, nor the reverse.
    pub async fn rotate_token(
        &self,
        id: GitAccountId,
        provider: ProviderKind,
        token: &str,
    ) -> GitResult<GitAccount> {
        let token = token.trim();
        let account = self.require_account(id).await?;
        if account.provider != provider {
            return Err(GitError::ProviderMismatch {
                account: account.provider,
                requested: provider,
            });
        }
        let user = self
            .providers
            .provider_with(&account, token)?
            .authenticated_user()
            .await?;
        if let Some(login) = &account.login
            && !login.eq_ignore_ascii_case(&user.login)
        {
            return Err(GitError::Conflict(format!(
                "this token belongs to {}, not {login}",
                user.login
            )));
        }
        // Read again: GitHub's answer may have taken a while.
        let mut account = self.require_account(id).await?;
        account.login = Some(user.login);
        account.has_token = true;
        // What the old token could do says nothing about the new one.
        self.accounts.save_access(id, None).await?;
        self.tokens.set(&account.token_ref(), token)?;
        self.accounts.update(&account).await?;
        Ok(account)
    }

    pub async fn list_accounts(&self) -> GitResult<Vec<GitAccount>> {
        Ok(self.accounts.list().await?)
    }

    pub async fn set_account_enabled(
        &self,
        id: GitAccountId,
        enabled: bool,
    ) -> GitResult<GitAccount> {
        let mut account = self.require_account(id).await?;
        account.enabled = enabled;
        self.accounts.update(&account).await?;
        Ok(account)
    }

    /// Remove an account, its token, and (by cascade) its connected repositories and watches.
    pub async fn remove_account(&self, id: GitAccountId) -> GitResult<bool> {
        let Some(account) = self.accounts.get(id).await? else {
            return Ok(false);
        };
        self.tokens.delete(&account.token_ref())?;
        Ok(self.accounts.delete(id).await?)
    }

    async fn require_account(&self, id: GitAccountId) -> GitResult<GitAccount> {
        self.accounts
            .get(id)
            .await?
            .ok_or_else(|| GitError::not_found("git account", id))
    }

    /// Repositories the account can access on the provider (for the "connect repository" picker).
    pub async fn list_remote_repositories(
        &self,
        account: GitAccountId,
        query: &RepoQuery,
    ) -> GitResult<Page<Repository>> {
        let account = self.require_account(account).await?;
        self.providers
            .provider_for(&account)?
            .list_repositories(query)
            .await
    }

    // ---- connected repositories ---------------------------------------------------

    /// Connect a repository to a project. With an account, access is verified
    /// on the provider and the default branch is taken from there.
    pub async fn connect_repository(&self, new: NewConnectedRepo) -> GitResult<ConnectedRepo> {
        new.policy.validate()?;
        new.templates.validate()?;
        if new.owner.trim().is_empty() || new.name.trim().is_empty() {
            return Err(GitError::invalid("repository owner and name are required"));
        }
        let mut default_branch = new.default_branch.clone();
        let (mut owner, mut name) = (new.owner.trim().to_string(), new.name.trim().to_string());
        if let Some(account_id) = new.account_id {
            let account = self.require_account(account_id).await?;
            let remote = self
                .providers
                .provider_for(&account)?
                .get_repository(&crate::provider::RepoRef::new(&owner, &name))
                .await?;
            // Use the provider's canonical spelling.
            owner = remote.owner;
            name = remote.name;
            default_branch.get_or_insert(remote.default_branch);
        }
        let id = RepositoryId::new();
        self.require_own_folder(id, new.local_path.as_deref())
            .await?;
        let now = aai_core::now();
        let repo = ConnectedRepo {
            id,
            account_id: new.account_id,
            company_id: new.company_id,
            project_id: new.project_id,
            owner,
            name,
            default_branch: default_branch.unwrap_or_else(|| "main".to_string()),
            local_path: new.local_path,
            pr_mode: new.pr_mode,
            merge_strategy: new.merge_strategy,
            policy: new.policy,
            templates: new.templates,
            created_at: now,
            updated_at: now,
        };
        self.repos.insert(&repo).await.map_err(|e| match &e {
            aai_storage::StorageError::Sqlx(sqlx::Error::Database(d))
                if d.is_unique_violation() =>
            {
                GitError::Conflict(format!(
                    "{} is already connected for this account",
                    repo.full_name()
                ))
            }
            _ => e.into(),
        })?;
        // Read back: the database may have filled in the company.
        self.get_repository(repo.id).await
    }

    /// Where `repo` lives on its host, from the app's own record (its
    /// provider account), and the credential for it; `None` without an
    /// account. Never read from the clone's git settings.
    pub async fn host_address(
        &self,
        repo: &ConnectedRepo,
    ) -> GitResult<Option<(String, Option<GitAuth>)>> {
        if repo.account_id.is_none() {
            return Ok(None);
        }
        let url = self
            .provider(repo)
            .await?
            .get_repository(&repo.repo_ref())
            .await?
            .clone_url;
        Ok(Some((url, self.git_auth(repo).await?)))
    }

    /// Save changed settings (mode, policy, templates, local path, project).
    pub async fn update_repository(&self, repo: &ConnectedRepo) -> GitResult<()> {
        repo.policy.validate()?;
        repo.templates.validate()?;
        self.require_own_folder(repo.id, repo.local_path.as_deref())
            .await?;
        if !self.repos.update(repo).await? {
            return Err(GitError::not_found("repository", repo.id));
        }
        Ok(())
    }

    /// One clone folder belongs to one repository record: two records on the
    /// same folder would keep two different records of where new work
    /// starts, and one without an account could start from a branch a work
    /// folder moved.
    async fn require_own_folder(&self, id: RepositoryId, folder: Option<&Path>) -> GitResult<()> {
        let Some(folder) = folder else {
            return Ok(());
        };
        let key = crate::worktree::path_key(folder);
        if let Some(other) = self.repos.list().await?.into_iter().find(|r| {
            r.id != id
                && r.local_path
                    .as_deref()
                    .is_some_and(|p| crate::worktree::path_key(p) == key)
        }) {
            return Err(GitError::Conflict(format!(
                "{} is already the folder of {}; one folder can belong to one repository only",
                folder.display(),
                other.full_name()
            )));
        }
        Ok(())
    }

    pub async fn get_repository(&self, id: RepositoryId) -> GitResult<ConnectedRepo> {
        self.repos
            .get(id)
            .await?
            .ok_or_else(|| GitError::not_found("repository", id))
    }

    pub async fn list_repositories(&self) -> GitResult<Vec<ConnectedRepo>> {
        Ok(self.repos.list().await?)
    }

    pub async fn list_project_repositories(
        &self,
        project: ProjectId,
    ) -> GitResult<Vec<ConnectedRepo>> {
        Ok(self.repos.list_for_project(project).await?)
    }

    pub async fn list_company_repositories(
        &self,
        company: CompanyId,
    ) -> GitResult<Vec<ConnectedRepo>> {
        Ok(self.repos.list_for_company(company).await?)
    }

    /// The repositories a task of `company` may work in: its project's own,
    /// else the company's that belong to no project; without a project, every
    /// repository of the company. Never another company's, and none whose
    /// company the owner has not chosen. The one rule for the app's own
    /// employees and for external agents.
    pub async fn repositories_for_work(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> GitResult<Vec<ConnectedRepo>> {
        let all = self.repos.list_for_company(company).await?;
        let Some(project) = project else {
            return Ok(all);
        };
        let (own, others): (Vec<_>, Vec<_>) =
            all.into_iter().partition(|r| r.project_id == Some(project));
        if !own.is_empty() {
            return Ok(own);
        }
        Ok(others
            .into_iter()
            .filter(|r| r.project_id.is_none())
            .collect())
    }

    /// Give a repository to a company and, optionally, one of its projects.
    /// The caller checks that the project is the company's.
    pub async fn assign_repository(
        &self,
        id: RepositoryId,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> GitResult<ConnectedRepo> {
        if !self.repos.assign(id, company, project).await? {
            return Err(GitError::not_found("repository", id));
        }
        self.get_repository(id).await
    }

    pub async fn disconnect_repository(&self, id: RepositoryId) -> GitResult<bool> {
        Ok(self.repos.delete(id).await?)
    }

    /// The web address of an account's host (`https://github.com/`).
    pub async fn web_address(&self, id: GitAccountId) -> GitResult<String> {
        Ok(web_origin(&self.require_account(id).await?))
    }

    /// The provider client for a connected repository.
    pub async fn provider(&self, repo: &ConnectedRepo) -> GitResult<Arc<dyn GitProvider>> {
        let id = repo.account_id.ok_or_else(|| {
            GitError::invalid(format!("{} is a local-only repository", repo.full_name()))
        })?;
        self.providers
            .provider_for(&self.require_account(id).await?)
    }

    /// Credentials for fetch/push over HTTPS, scoped to the provider's host.
    /// `None` for local-only repositories.
    pub async fn git_auth(&self, repo: &ConnectedRepo) -> GitResult<Option<GitAuth>> {
        let Some(id) = repo.account_id else {
            return Ok(None);
        };
        let account = self.require_account(id).await?;
        let token = self.tokens.get(&account.token_ref())?.ok_or_else(|| {
            GitError::MissingCredential(format!(
                "no token stored for git account '{}'",
                account.display_name
            ))
        })?;
        let auth = GitAuth::token(web_origin(&account), token);
        // Forgejo takes the token as the password of the account's own login
        // (API usage docs, "Authentication": HTTP basic authentication).
        Ok(Some(match (account.provider, &account.login) {
            (ProviderKind::Forgejo, Some(login)) => auth.with_username(login),
            _ => auth,
        }))
    }

    // ---- enforced local operations --------------------------------------------------

    /// Commit the staged changes in `workdir` as `identity`, if the policy allows.
    ///
    /// Refused (nothing is committed) when the branch is protected, a blocked
    /// path or file is touched, a secret or blocked keyword/dependency is
    /// added, or a size limit is exceeded.
    pub async fn commit(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        message: &str,
        identity: &Identity,
    ) -> GitResult<CommitResult> {
        let git = self.cli.open(workdir).await?;
        let branch = git.current_branch().await?.ok_or_else(|| {
            GitError::invalid("cannot commit on a detached HEAD; switch to a branch")
        })?;
        let diff = git.diff(&DiffTarget::Staged, &inspect_options()).await?;
        let change = ChangeSet::from_diff(Stage::Commit, &branch, None, &diff);
        let report = evaluate_change(&repo.policy, &change);
        if !report.allowed {
            return Err(GitError::PolicyDenied {
                operation: "commit",
                report: Box::new(report),
            });
        }
        let commit = git.commit(message, identity).await?;
        self.trace.add_commit(repo.id, &branch, &commit).await?;
        Ok(CommitResult {
            commit,
            branch,
            report,
        })
    }

    /// Push `branch` to `origin`, if the policy allows.
    ///
    /// Direct pushes to protected branches are refused unless the policy opts
    /// in; forcing needs both `force = true` and `allow_force_push`, and is
    /// never possible on a protected branch. The outgoing commits are also
    /// evaluated, so work committed outside [`commit`](Self::commit) is still checked.
    pub async fn push(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        force: bool,
    ) -> GitResult<PolicyReport> {
        let base = self.work_branch(repo).await?;
        self.push_checked(repo, workdir, branch, &base, force, None, None)
            .await
    }

    /// [`push`](Self::push) with `force = true`, leased on the exact commit
    /// the caller last saw on the remote (see [`Repo::push_with_lease`]).
    pub async fn push_with_lease(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        expected: &str,
    ) -> GitResult<PolicyReport> {
        self.push_checked(
            repo,
            workdir,
            branch,
            &repo.default_branch,
            true,
            Some(expected),
            None,
        )
        .await
    }

    /// [`push`](Self::push) of exactly `commit`, which must be what the
    /// branch is at: what a person looked at, and nothing newer.
    pub async fn push_commit(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        commit: &str,
    ) -> GitResult<PolicyReport> {
        let base = self.work_branch(repo).await?;
        self.push_checked(repo, workdir, branch, &base, false, None, Some(commit))
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn push_checked(
        &self,
        repo: &ConnectedRepo,
        workdir: &Path,
        branch: &str,
        base_branch: &str,
        force: bool,
        lease: Option<&str>,
        only: Option<&str>,
    ) -> GitResult<PolicyReport> {
        let gate = check_push(&repo.policy, branch, force);
        if !gate.allowed {
            return Err(GitError::PolicyDenied {
                operation: "push",
                report: Box::new(gate),
            });
        }
        let git = self.cli.open(workdir).await?;
        if let Some(commit) = only
            && git.rev_parse(&format!("refs/heads/{branch}")).await? != commit
        {
            return Err(GitError::Conflict(format!(
                "'{branch}' has changed since it was looked at; nothing was pushed"
            )));
        }
        let mut report = gate;
        // A work branch is compared with the branch its PR goes into (the
        // default branch unless the caller names another, e.g. `dev`). That
        // base branch itself (direct push explicitly allowed) is compared with
        // what origin has; on the very first push there is nothing to compare
        // against.
        check_branch_name(base_branch)?;
        let remote_base = format!("origin/{base_branch}");
        let base = if branch != base_branch {
            Some(resolve_base(&git, base_branch).await?)
        } else if git.rev_parse(&remote_base).await.is_ok() {
            Some(remote_base)
        } else {
            None
        };
        if let Some(base) = base {
            let diff = git
                .diff(
                    &DiffTarget::MergeBase {
                        base,
                        head: only.unwrap_or(branch).to_string(),
                    },
                    &inspect_options(),
                )
                .await?;
            report = evaluate_change(
                &repo.policy,
                &ChangeSet::from_diff(Stage::Push, branch, Some(base_branch.to_string()), &diff),
            );
            if !report.allowed {
                return Err(GitError::PolicyDenied {
                    operation: "push",
                    report: Box::new(report),
                });
            }
        }
        let auth = self.git_auth(repo).await?;
        let opts = PushOptions {
            set_upstream: true,
            force,
            auth,
        };
        match (lease, only) {
            (_, Some(commit)) => git.push_commit(commit, branch, opts.auth.as_ref()).await?,
            (Some(expected), None) => {
                git.push_with_lease("origin", branch, expected, &opts)
                    .await?
            }
            (None, None) => git.push("origin", branch, &opts).await?,
        }
        Ok(report)
    }

    // ---- pull requests ------------------------------------------------------------

    /// Evaluate the policy and act according to the repository's [`PrMode`]:
    /// `Manual` prepares a description and waits; `AutoPr`/`AutoMerge` open
    /// the pull request. Merging is a separate, gated step
    /// ([`try_auto_merge`](Self::try_auto_merge)). `mode_override` lets a
    /// caller (e.g. an issue watch with its own mode) be stricter or looser
    /// for this one request.
    pub async fn open_pull_request(
        &self,
        repo: &ConnectedRepo,
        request: PullRequestRequest,
        mode_override: Option<PrMode>,
    ) -> GitResult<PullRequestOutcome> {
        let base = match &request.base {
            Some(b) => b.clone(),
            None => self.work_branch(repo).await?,
        };
        if request.head == base {
            return Err(GitError::invalid(
                "pull request head and base are the same branch",
            ));
        }
        let git = self.cli.open(&request.workdir).await?;
        let base_ref = resolve_base(&git, &base).await?;
        let diff = git
            .diff(
                &DiffTarget::MergeBase {
                    base: base_ref,
                    head: request.head.clone(),
                },
                &inspect_options(),
            )
            .await?;
        if diff.stat.is_empty() {
            return Err(GitError::invalid(format!(
                "'{}' has no changes compared to '{base}'",
                request.head
            )));
        }
        let report = evaluate_change(
            &repo.policy,
            &ChangeSet::from_diff(Stage::PullRequest, &request.head, Some(base.clone()), &diff),
        );
        if !report.allowed {
            return Err(GitError::PolicyDenied {
                operation: "pull request",
                report: Box::new(report),
            });
        }
        let title = repo.templates.pr_title(&request.vars)?;
        if title.is_empty() {
            return Err(GitError::invalid("pull request title is empty"));
        }
        let body = repo.templates.pr_body(&request.vars)?;
        let link = BranchLink {
            task_id: request.vars.task_id,
            employee_id: request.vars.employee_id,
            issue_number: request.vars.issue_number,
            base_branch: Some(base.clone()),
        };
        self.trace
            .link_branch(repo.id, &request.head, &link)
            .await?;

        match mode_override.unwrap_or(repo.pr_mode) {
            PrMode::Manual => {
                self.proposals
                    .save(&NewProposal {
                        repository_id: repo.id,
                        branch: request.head.clone(),
                        task_id: link.task_id,
                        employee_id: link.employee_id,
                        base_branch: base.clone(),
                        head_commit: git
                            .rev_parse(&format!("refs/heads/{}", request.head))
                            .await?,
                        title: title.clone(),
                        body: body.clone(),
                        files: publish::files(&diff.stat),
                        state: ProposalState::Ready,
                        problem: None,
                    })
                    .await?;
                self.trace
                    .set_pull_request(
                        repo.id,
                        &request.head,
                        None,
                        None,
                        TracePrState::DraftPrepared,
                    )
                    .await?;
                Ok(PullRequestOutcome::Prepared {
                    draft: PullRequestDraft {
                        title,
                        body,
                        head: request.head,
                        base,
                    },
                    report,
                })
            }
            PrMode::AutoPr | PrMode::AutoMerge => {
                let provider = self.provider(repo).await?;
                let new = NewPullRequest {
                    title,
                    body,
                    head: request.head.clone(),
                    base,
                    draft: request.draft,
                    labels: request.labels,
                    reviewers: request.reviewers,
                };
                let pr = provider.create_pull_request(&repo.repo_ref(), &new).await?;
                // One prepared earlier for this branch is open now.
                if let Some(prepared) = self.proposals.for_branch(repo.id, &request.head).await? {
                    self.proposals
                        .opened(prepared.id, &prepared.head_commit, pr.number, &pr.html_url)
                        .await?;
                }
                self.trace
                    .set_pull_request(
                        repo.id,
                        &request.head,
                        Some(pr.number),
                        Some(&pr.html_url),
                        TracePrState::Open,
                    )
                    .await?;
                self.notify_pull_request_opened(PullRequestOpened {
                    repository_id: repo.id,
                    number: pr.number,
                    head: request.head,
                    base: new.base,
                    employee_id: link.employee_id,
                    task_id: link.task_id,
                });
                Ok(PullRequestOutcome::Opened {
                    pull_request: Box::new(pr),
                    report,
                })
            }
        }
    }

    /// Policy report for a pull request's actual content: fetches `origin` and
    /// evaluates the diff between the base branch and the PR's head commit as
    /// the provider reports it (not whatever a local branch happens to hold).
    pub async fn pull_request_policy_report(
        &self,
        repo: &ConnectedRepo,
        pr: &PullRequest,
    ) -> GitResult<PolicyReport> {
        let local = repo.local_path.as_ref().ok_or_else(|| {
            GitError::invalid(format!(
                "{} has no local clone to evaluate the policy against",
                repo.full_name()
            ))
        })?;
        let git = self.cli.open(local).await?;
        let auth = self.git_auth(repo).await?;
        git.fetch("origin", auth.as_ref()).await?;
        let base = format!("origin/{}", pr.base_ref);
        let diff = git
            .diff(
                &DiffTarget::MergeBase {
                    base,
                    head: pr.head_sha.clone(),
                },
                &inspect_options(),
            )
            .await?;
        Ok(evaluate_change(
            &repo.policy,
            &ChangeSet::from_diff(
                Stage::PullRequest,
                &pr.head_ref,
                Some(pr.base_ref.clone()),
                &diff,
            ),
        ))
    }

    /// Gather the facts and compute [`MergeReadiness`] for a pull request.
    pub async fn assess_merge(
        &self,
        repo: &ConnectedRepo,
        pr_number: u64,
        mode: Option<PrMode>,
    ) -> GitResult<MergeAssessment> {
        let provider = self.provider(repo).await?;
        let repo_ref = repo.repo_ref();
        let pr = provider.get_pull_request(&repo_ref, pr_number).await?;
        let report = self.pull_request_policy_report(repo, &pr).await?;
        let checks = provider
            .pull_request_checks(&repo_ref, &pr.head_sha)
            .await?;
        let reviews = provider.pull_request_reviews(&repo_ref, pr_number).await?;
        let protection = provider.branch_protection(&repo_ref, &pr.base_ref).await?;
        let readiness = merge_readiness(&MergeInputs {
            mode: mode.unwrap_or(repo.pr_mode),
            policy: &repo.policy,
            report: &report,
            pr: &pr,
            checks: &checks,
            reviews: &reviews,
            protection: &protection,
            strategy: repo.merge_strategy,
        });
        Ok(MergeAssessment {
            readiness,
            pull_request: pr,
            report,
        })
    }

    /// Merge the pull request if - and only if - every requirement holds.
    ///
    /// Returns `NotReady` with the blockers otherwise; nothing is merged, no
    /// protection is bypassed. The merge is pinned to the head commit that was
    /// assessed, so a push that lands in between cannot slip through.
    pub async fn try_auto_merge(
        &self,
        repo: &ConnectedRepo,
        pr_number: u64,
        mode: Option<PrMode>,
    ) -> GitResult<AutoMergeOutcome> {
        let assessment = self.assess_merge(repo, pr_number, mode).await?;
        if !assessment.readiness.ready {
            return Ok(AutoMergeOutcome::NotReady(assessment.readiness));
        }
        let provider = self.provider(repo).await?;
        let request = MergeRequest {
            strategy: repo.merge_strategy,
            expected_head_sha: Some(assessment.pull_request.head_sha.clone()),
            commit_title: None,
            commit_message: None,
        };
        let result = provider
            .merge_pull_request(&repo.repo_ref(), pr_number, &request)
            .await?;
        if !result.merged {
            return Err(GitError::Conflict(format!(
                "the provider did not merge pull request #{pr_number}: {}",
                result.message
            )));
        }
        self.trace
            .mark_merged(repo.id, pr_number, result.sha.as_deref(), aai_core::now())
            .await?;
        Ok(AutoMergeOutcome::Merged {
            sha: result.sha,
            readiness: assessment.readiness,
        })
    }

    /// Create a release and link it to the merged pull requests it ships.
    pub async fn create_release(
        &self,
        repo: &ConnectedRepo,
        new: &NewRelease,
        shipped_pull_requests: &[u64],
    ) -> GitResult<Release> {
        let release = self
            .provider(repo)
            .await?
            .create_release(&repo.repo_ref(), new)
            .await?;
        self.trace
            .set_release(repo.id, shipped_pull_requests, &release.tag_name)
            .await?;
        Ok(release)
    }
}

/// Diff settings for policy inspection: no context lines, generous cap. A diff
/// beyond the cap is flagged truncated and the policy then refuses it.
fn inspect_options() -> DiffOptions {
    DiffOptions {
        max_patch_bytes: 8 * 1024 * 1024,
        context_lines: 0,
        paths: Vec::new(),
        stat_only: false,
    }
}

/// `origin/<branch>` when the remote-tracking ref exists, else the local branch.
async fn resolve_base(git: &Repo, branch: &str) -> GitResult<String> {
    let remote = format!("origin/{branch}");
    if git.rev_parse(&remote).await.is_ok() {
        return Ok(remote);
    }
    match git.rev_parse(branch).await {
        Ok(_) => Ok(branch.to_string()),
        Err(_) => Err(GitError::invalid(format!(
            "base branch '{branch}' does not exist locally or on origin; fetch first"
        ))),
    }
}

/// The web origin git talks to for an account (`https://github.com/`, the
/// host of an Enterprise API URL, or a Forgejo instance's address with its
/// path), used to scope the credential header.
fn web_origin(account: &GitAccount) -> String {
    if account.provider == ProviderKind::Forgejo
        && let Some(base) = &account.base_url
    {
        return crate::provider::forgejo_web_root(base);
    }
    match &account.base_url {
        None => "https://github.com/".to_string(),
        Some(base) => {
            let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
            let host = rest.split('/').next().unwrap_or(rest);
            // api.github.com serves the API for github.com.
            let host = if host.eq_ignore_ascii_case("api.github.com") {
                "github.com"
            } else {
                host
            };
            format!("{scheme}://{host}/")
        }
    }
}

#[async_trait::async_trait]
impl crate::worktree::HostAddress for GitService {
    async fn host_address(&self, id: RepositoryId) -> GitResult<Option<(String, Option<GitAuth>)>> {
        let repo = self.get_repository(id).await?;
        GitService::host_address(self, &repo).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(base: Option<&str>) -> GitAccount {
        account_of(ProviderKind::GitHub, base)
    }

    fn account_of(provider: ProviderKind, base: Option<&str>) -> GitAccount {
        let now = aai_core::now();
        GitAccount {
            id: GitAccountId::new(),
            provider,
            display_name: "x".into(),
            auth_kind: AuthKind::PersonalAccessToken,
            base_url: base.map(str::to_string),
            login: None,
            has_token: true,
            enabled: true,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn credential_scope_follows_the_account_host() {
        assert_eq!(web_origin(&account(None)), "https://github.com/");
        assert_eq!(
            web_origin(&account(Some("https://api.github.com"))),
            "https://github.com/"
        );
        assert_eq!(
            web_origin(&account(Some("https://ghe.corp.example/api/v3"))),
            "https://ghe.corp.example/"
        );
        assert_eq!(
            web_origin(&account(Some("http://127.0.0.1:8080"))),
            "http://127.0.0.1:8080/"
        );
        // A Forgejo instance under a path keeps its path.
        assert_eq!(
            web_origin(&account_of(
                ProviderKind::Forgejo,
                Some("https://git.example.com/forgejo/api/v1")
            )),
            "https://git.example.com/forgejo/"
        );
        assert_eq!(
            web_origin(&account_of(
                ProviderKind::Forgejo,
                Some("https://codeberg.org/api/v1")
            )),
            "https://codeberg.org/"
        );
    }

    #[test]
    fn new_account_debug_hides_the_token() {
        let n = NewGitAccount {
            provider: ProviderKind::GitHub,
            display_name: "d".into(),
            base_url: None,
            token: "ghp_supersecret".into(),
        };
        assert!(!format!("{n:?}").contains("supersecret"));
    }
}
