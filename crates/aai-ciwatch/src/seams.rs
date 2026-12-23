//! What the application plugs in: task creation, owner notification, the
//! emergency stop and pauses, repository selection and GitHub clients.

use crate::api::{GitHubApi, RestGitHub};
use crate::comments::{CommentAlert, CommentTaskRequest};
use crate::error::{CiError, CiResult};
use crate::store::parse_id;
use crate::text::{FixTaskRequest, OwnerAlert};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_git::{AccountStore, RepoRef, RepoStore, RepositoryId, TokenStore};
use aai_tasks::{Actor, NewTask, Origin, Priority, TaskService, TaskStatus};
use async_trait::async_trait;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Creates the fix task. Called at most once per (PR, head SHA).
#[async_trait]
pub trait FixTaskSink: Send + Sync {
    async fn create_fix_task(&self, request: &FixTaskRequest) -> CiResult<TaskId>;
    /// One task for a batch of review comments.
    async fn create_comment_task(&self, request: &CommentTaskRequest) -> CiResult<TaskId>;
    /// Whether the employee still has this task to do or is working on it.
    async fn task_underway(&self, task: TaskId) -> CiResult<bool>;
}

/// Tells the owner the attempt cap was reached (once per failing streak).
#[async_trait]
pub trait OwnerNotifier: Send + Sync {
    async fn attempts_exhausted(&self, alert: &OwnerAlert) -> CiResult<()>;
    /// The same for tasks made from review comments.
    async fn comment_tasks_exhausted(&self, alert: &CommentAlert) -> CiResult<()>;
}

/// The emergency stop and scoped pauses.
#[async_trait]
pub trait WorkGate: Send + Sync {
    /// While engaged, a tick makes no request and creates nothing.
    fn emergency_stopped(&self) -> bool;
    /// Whether new work for this employee is on hold (employee, department
    /// or company pause). A held failure is retried by a later poll.
    async fn employee_paused(&self, employee: EmployeeId) -> CiResult<bool>;
}

/// Whether agents work on a repository (the owner's selection, shared with aai-reposync).
#[async_trait]
pub trait RepoSelection: Send + Sync {
    async fn selected(&self, repo: RepositoryId) -> CiResult<bool>;
}

/// Builds a client for a connected repository.
#[async_trait]
pub trait ClientFactory: Send + Sync {
    /// A GitHub client. Refuses other servers: callers of this ask GitHub's
    /// own questions.
    async fn client_for(&self, repo: RepositoryId) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)>;

    /// A client for the CI watch and review comments, which also know
    /// Forgejo ([`GitHubApi::host`] says which). GitHub only unless a
    /// factory says otherwise.
    async fn watch_client_for(
        &self,
        repo: RepositoryId,
    ) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        self.client_for(repo).await
    }
}

/// Fix tasks through the task engine: created as the system with origin
/// `ci_watch:<repository id>` or `pr_comments:<repository id>`, `Ready`, high priority, assigned to the PR's
/// employee in that employee's company, in the source task's project.
#[derive(Clone)]
pub struct TaskServiceSink {
    tasks: TaskService,
    pool: SqlitePool,
}

impl TaskServiceSink {
    pub fn new(tasks: TaskService, pool: SqlitePool) -> Self {
        Self { tasks, pool }
    }

    async fn create(&self, r: NewFix) -> CiResult<TaskId> {
        let company: Option<String> =
            sqlx::query_scalar("SELECT company_id FROM employees WHERE id=?")
                .bind(r.employee_id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        let company: CompanyId = match company {
            Some(c) => parse_id("company", &c)?,
            None => return Err(CiError::NotFound(format!("employee {}", r.employee_id))),
        };
        let project = match r.source_task_id {
            Some(t) => match self.tasks.get_task(t).await {
                Ok(task) => task.project,
                Err(aai_tasks::TaskError::NotFound { .. }) => None,
                Err(e) => return Err(CiError::App(format!("task service: {e}"))),
            },
            None => None,
        };
        let origin = Origin::new(r.origin).map_err(|e| CiError::invalid(e.to_string()))?;
        let mut new = NewTask::new(company, r.title);
        new.project = project;
        new.description = r.description;
        new.assignee = Some(r.employee_id);
        new.priority = Priority::High;
        new.status = Some(TaskStatus::Ready);
        let task = self
            .tasks
            .acting_with_origin(Actor::System, origin)
            .create_task(new)
            .await
            .map_err(|e| CiError::App(format!("task service: {e}")))?;
        Ok(task.id)
    }
}

/// A task for the employee who owns a PR.
struct NewFix {
    employee_id: EmployeeId,
    source_task_id: Option<TaskId>,
    origin: String,
    title: String,
    description: String,
}

#[async_trait]
impl FixTaskSink for TaskServiceSink {
    async fn create_fix_task(&self, r: &FixTaskRequest) -> CiResult<TaskId> {
        self.create(NewFix {
            employee_id: r.employee_id,
            source_task_id: r.source_task_id,
            origin: format!("ci_watch:{}", r.repository_id),
            title: r.title(),
            description: r.description(),
        })
        .await
    }

    async fn create_comment_task(&self, r: &CommentTaskRequest) -> CiResult<TaskId> {
        self.create(NewFix {
            employee_id: r.employee_id,
            source_task_id: r.source_task_id,
            origin: format!("pr_comments:{}", r.repository_id),
            title: r.title(),
            description: r.description(),
        })
        .await
    }

    async fn task_underway(&self, task: TaskId) -> CiResult<bool> {
        match self.tasks.get_task(task).await {
            Ok(t) => Ok(matches!(
                t.status,
                TaskStatus::Ready | TaskStatus::Assigned | TaskStatus::InProgress
            )),
            Err(aai_tasks::TaskError::NotFound { .. }) => Ok(false),
            Err(e) => Err(CiError::App(format!("task service: {e}"))),
        }
    }
}

/// The selection aai-reposync stores (`repo_sync_settings.selected_for_agents`).
#[derive(Clone)]
pub struct RepoSyncSelection {
    pool: SqlitePool,
}

impl RepoSyncSelection {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl RepoSelection for RepoSyncSelection {
    async fn selected(&self, repo: RepositoryId) -> CiResult<bool> {
        let v: Option<bool> = sqlx::query_scalar(
            "SELECT selected_for_agents FROM repo_sync_settings WHERE repository_id=?",
        )
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(v.unwrap_or(false))
    }
}

/// Clients from the stored git account of a repository and its token.
pub struct StoredAccountClients {
    repos: RepoStore,
    accounts: AccountStore,
    tokens: Arc<dyn TokenStore>,
}

impl StoredAccountClients {
    pub fn new(pool: SqlitePool, tokens: Arc<dyn TokenStore>) -> Self {
        Self {
            repos: RepoStore::new(pool.clone()),
            accounts: AccountStore::new(pool),
            tokens,
        }
    }
}

impl StoredAccountClients {
    /// The repository, its enabled account and its token.
    async fn account_of(
        &self,
        repo: RepositoryId,
    ) -> CiResult<(aai_git::ConnectedRepo, aai_git::GitAccount, String)> {
        let r = self
            .repos
            .get(repo)
            .await?
            .ok_or_else(|| CiError::NotFound(format!("repository {repo}")))?;
        let account_id = r.account_id.ok_or_else(|| {
            CiError::invalid(format!("{} has no git account (local only)", r.full_name()))
        })?;
        let account = self
            .accounts
            .get(account_id)
            .await?
            .ok_or_else(|| CiError::NotFound(format!("git account {account_id}")))?;
        if !account.enabled {
            return Err(CiError::Forbidden(format!(
                "git account '{}' is disabled",
                account.display_name
            )));
        }
        if !matches!(
            account.provider,
            aai_git::ProviderKind::GitHub | aai_git::ProviderKind::Forgejo
        ) {
            return Err(CiError::invalid(format!(
                "{} is on a server this app does not read test results from",
                r.full_name()
            )));
        }
        let token = self.tokens.get(&account.token_ref())?.ok_or_else(|| {
            CiError::MissingCredential(format!("no token for '{}'", account.display_name))
        })?;
        Ok((r, account, token))
    }
}

#[async_trait]
impl ClientFactory for StoredAccountClients {
    async fn client_for(&self, repo: RepositoryId) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        let (r, account, token) = self.account_of(repo).await?;
        if account.provider != aai_git::ProviderKind::GitHub {
            // Said plainly, not faked: these features read GitHub's own APIs.
            return Err(CiError::invalid(format!(
                "{} is not on GitHub: automations started by events and channel updates \
                 work with GitHub repositories only for now",
                r.full_name()
            )));
        }
        let base = account
            .base_url
            .clone()
            .unwrap_or_else(|| "https://api.github.com".to_string());
        Ok((r.repo_ref(), Arc::new(RestGitHub::new(&base, &token)?)))
    }

    async fn watch_client_for(
        &self,
        repo: RepositoryId,
    ) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        let (r, account, token) = self.account_of(repo).await?;
        let api = match account.provider {
            aai_git::ProviderKind::Forgejo => {
                // The API base the account was connected with
                // (`forgejo_api_base`); the token goes only there.
                let base = account.base_url.clone().ok_or_else(|| {
                    CiError::invalid(format!(
                        "git account '{}' has no Forgejo server address",
                        account.display_name
                    ))
                })?;
                RestGitHub::forgejo(&base, &token)?
            }
            _ => RestGitHub::new(
                account
                    .base_url
                    .as_deref()
                    .unwrap_or("https://api.github.com"),
                &token,
            )?,
        };
        Ok((r.repo_ref(), Arc::new(api)))
    }
}
