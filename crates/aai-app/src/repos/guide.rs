//! From "connect GitHub" to the first pull request, as one checklist.
//!
//! Every step's state is read from the app each time it is asked for:
//! nothing is ticked and kept, so a step that was undone later (a token
//! taken back, a folder deleted) is open again. Reading changes nothing;
//! each step is carried out by the command that its own screen uses.

use super::{PullRequestView, RepoFinishChoice};
use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::{ConnectionStatus, PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT};
use aai_git::pr::{ProposalState, TracePrState, TraceRecord};
use aai_git::provider::ProviderKind;
use aai_git::service::{AccountAccess, RightState, TokenRight};
use aai_git::{ConnectedRepo, GitAccount, GitError, RepositoryId};
use aai_org::Employee;
use aai_org::model::EmploymentStatus;
use aai_reposync::{PollState, RepoSyncSettings};
use aai_security::{Action, Actor, Resource};
use aai_staffing::ModelCatalogue;
use aai_storage::StorageError;
use aai_storage::sqlx::{self, Row};
use aai_tasks::{Task, TaskFilter, TaskStatus};
use aai_workforce::permissions_for;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Pull requests looked at per repository.
const LISTED: u32 = 50;
/// Newest tasks of the company looked at for one that is meant for the
/// repository and has not begun there.
const RECENT_TASKS: usize = 50;

/// What an employee on the app's own engine needs to hand in code.
const CODE_TOOLS: [&str; 5] = ["fs.write", "git.read", "git.write", "git.push", "git.pr"];

/// In the order they are done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideStepId {
    Git,
    Github,
    Repository,
    Company,
    Employee,
    Finish,
    Task,
    PullRequest,
}

/// What is missing for a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideProblem {
    GitMissing,
    NotConnected,
    /// What the token may do was never asked.
    NotChecked,
    /// GitHub no longer accepts the token.
    TokenRefused,
    /// The token reaches no repository at all.
    NothingReachable,
    /// The token may not send branches or open pull requests.
    RightsMissing,
    NoRepository,
    NotDownloaded,
    /// The folder was deleted, moved, or is no copy of a repository.
    FolderGone,
    NoCompany,
    NoCompanyChosen,
    NobodyHired,
    NobodyReady,
    /// "Employees may work here" is off.
    ClosedToEmployees,
    /// Employees may not make branches of their own here.
    NoNewBranches,
    NotChosen,
    NoTask,
    /// It exists, but nobody began it.
    TaskNotStarted,
    /// It stands still; its run says why.
    TaskHeld,
    TaskFailed,
    /// It is finished and no pull request came of it.
    TaskWithoutChanges,
    /// Prepared; a person opens it.
    ReadyToOpen,
    /// The repository's rules refused the change.
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GuideStep {
    pub id: GuideStepId,
    pub done: bool,
    /// `None` on an open step: an earlier one comes first, or it is being
    /// worked on.
    pub problem: Option<GuideProblem>,
}

/// Why an employee cannot hand in code from the repository yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideBlocker {
    Paused,
    /// No AI is connected.
    NoAi,
    /// Works on the app's own engine, without the tools for code.
    NoCodeTools,
    /// The agent app they work through is not allowed for them.
    AppNotAllowed,
    /// They may use the app, but not change files with it.
    FilesNotAllowed,
    AppMissing,
    AppSignedOut,
    /// Switched off, or it cannot work without a person at its window.
    AppOff,
    /// The app may load settings from the repository, and the owner has not
    /// said that this repository is trusted.
    RepositoryNotTrusted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuideEmployee {
    pub id: EmployeeId,
    pub name: String,
    pub title: String,
    /// The agent app they work through, by name.
    pub app: Option<String>,
    /// `None`: ready.
    pub blocker: Option<GuideBlocker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuideRepository {
    pub id: RepositoryId,
    /// `owner/name`.
    pub name: String,
    pub company_id: Option<CompanyId>,
    pub project_id: Option<ProjectId>,
    /// The branch pull requests go into.
    pub work_branch: String,
    pub local_path: Option<PathBuf>,
    /// It has a pull request already.
    pub opened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuideTask {
    pub id: TaskId,
    pub title: String,
    pub company_id: CompanyId,
    pub assignee: Option<EmployeeId>,
    /// Its newest run, whose status says why it stands still.
    pub run_id: Option<RunId>,
    pub working: bool,
    /// Why it could not be worked on, as the app said it.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuidePrState {
    Open,
    Merged,
    Closed,
}

/// A pull request that is on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuidePullRequest {
    pub number: u64,
    pub url: Option<String>,
    pub title: Option<String>,
    pub state: GuidePrState,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PullRequestGuide {
    pub steps: Vec<GuideStep>,
    /// The first step that is not done; `None` at the end.
    pub current: Option<GuideStepId>,
    pub stopped: bool,
    pub account: Option<GitAccount>,
    /// Rights the token lacks for this.
    pub missing_rights: Vec<TokenRight>,
    /// Some of them could not be established.
    pub rights_unsure: bool,
    /// The repositories the guide can be followed for, newest first.
    pub repositories: Vec<GuideRepository>,
    pub repository: Option<RepositoryId>,
    /// Of the repository's company.
    pub employees: Vec<GuideEmployee>,
    pub finish: Option<RepoFinishChoice>,
    pub task: Option<GuideTask>,
    /// Waiting for a click, or refused.
    pub prepared: Option<PullRequestView>,
    pub pull_request: Option<GuidePullRequest>,
}

/// Which repository the guide is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideFor {
    /// The newest one that has no pull request yet, else the newest.
    Latest,
    Repository(RepositoryId),
    /// One that is not connected yet.
    Another,
}

fn verdict(id: GuideStepId, problem: Option<GuideProblem>) -> GuideStep {
    GuideStep {
        id,
        done: problem.is_none(),
        problem,
    }
}

/// Not done, with nothing to say about it yet.
fn later(id: GuideStepId) -> GuideStep {
    GuideStep {
        id,
        done: false,
        problem: None,
    }
}

/// The rights this needs that are in `state`.
fn rights(access: &AccountAccess, state: RightState) -> Vec<TokenRight> {
    access
        .rights
        .iter()
        .filter(|r| {
            r.state == state && matches!(r.right, TokenRight::Contents | TokenRight::PullRequests)
        })
        .map(|r| r.right)
        .collect()
}

/// What is wrong with a connected token. `poll` is what the repository's
/// regular check last met.
fn token_problem(access: Option<&AccountAccess>, poll: Option<&PollState>) -> Option<GuideProblem> {
    let refused = poll.is_some_and(|p| {
        p.auth_failures > 0
            && p.last_checked_at
                .is_some_and(|at| access.is_none_or(|a| at > a.checked_at))
    });
    let Some(access) = access else {
        return Some(if refused {
            GuideProblem::TokenRefused
        } else {
            GuideProblem::NotChecked
        });
    };
    if refused {
        Some(GuideProblem::TokenRefused)
    } else if !rights(access, RightState::Missing).is_empty() {
        Some(GuideProblem::RightsMissing)
    } else if access.repositories.is_empty() && !access.more {
        Some(GuideProblem::NothingReachable)
    } else {
        None
    }
}

/// A pull request on GitHub, the task behind it and when it began.
type Opened = (GuidePullRequest, Option<TaskId>, DateTime<Utc>);

/// The newest pull request that is on GitHub: from finished work, or
/// followed for an employee who opened it with their own tools.
fn opened(prepared: &[PullRequestView], traces: Vec<TraceRecord>) -> Option<Opened> {
    let own = prepared.iter().filter_map(|p| {
        let state = match (p.merged, p.closed) {
            (true, _) => GuidePrState::Merged,
            (_, true) => GuidePrState::Closed,
            _ => GuidePrState::Open,
        };
        let pr = GuidePullRequest {
            number: p.proposal.pr_number?,
            url: p.proposal.pr_url.clone(),
            title: Some(p.proposal.title.clone()),
            state,
        };
        Some((pr, p.proposal.task_id, p.proposal.created_at))
    });
    let listed = |number| {
        prepared
            .iter()
            .any(|p| p.proposal.pr_number == Some(number))
    };
    let followed = traces.into_iter().filter_map(|t| {
        let number = t.pr_number.filter(|n| !listed(*n))?;
        let state = match t.pr_state {
            Some(TracePrState::Merged) => GuidePrState::Merged,
            Some(TracePrState::Closed) => GuidePrState::Closed,
            _ => GuidePrState::Open,
        };
        let pr = GuidePullRequest {
            number,
            url: t.pr_url,
            title: None,
            state,
        };
        Some((pr, t.task_id, t.created_at))
    });
    own.chain(followed).max_by_key(|(_, _, at)| *at)
}

fn app_blocker(view: &crate::ext_agents::ExtAgentView) -> Option<GuideBlocker> {
    if !view.detection.installed {
        return Some(GuideBlocker::AppMissing);
    }
    match &view.connection {
        ConnectionStatus::CliMissing { .. } => Some(GuideBlocker::AppMissing),
        ConnectionStatus::NotSignedIn | ConnectionStatus::KeyNotSet => {
            Some(GuideBlocker::AppSignedOut)
        }
        ConnectionStatus::NotAllowedByVendorTerms { .. }
        | ConnectionStatus::VisibleTerminalOnly => Some(GuideBlocker::AppOff),
        // What is not known, the app says itself when it starts.
        ConnectionStatus::SignedIn
        | ConnectionStatus::KeySet
        | ConnectionStatus::UnclearAskVendor { .. }
        | ConnectionStatus::Unknown { .. } => None,
    }
}

/// One repository with what the guide needs to know of it.
struct Looked {
    repo: ConnectedRepo,
    settings: RepoSyncSettings,
    poll: PollState,
    prepared: Vec<PullRequestView>,
    opened: Option<Opened>,
}

impl AppCore {
    /// The checklist as it stands now, for a person who may change
    /// repository settings.
    pub async fn pull_request_guide(
        &self,
        actor: &Actor,
        about: GuideFor,
    ) -> CoreResult<PullRequestGuide> {
        self.require_repo_owner(actor).await?;
        self.security
            .require(actor, Action::AccountView, &Resource::Account(None))
            .await?;
        let accounts: Vec<GitAccount> = self
            .git
            .list_accounts()
            .await?
            .into_iter()
            .filter(|a| a.provider == ProviderKind::GitHub && a.enabled && a.has_token)
            .collect();
        let looked = self.guide_repositories(&accounts).await?;
        let chosen = match about {
            GuideFor::Another => None,
            GuideFor::Repository(id) => Some(
                looked
                    .iter()
                    .find(|l| l.repo.id == id)
                    .ok_or_else(|| CoreError::not_found("repository", id))?,
            ),
            GuideFor::Latest => looked
                .iter()
                .find(|l| l.opened.is_none())
                .or(looked.first()),
        };

        let git =
            !matches!(self.git.cli().version().await, Err(e) if !matches!(e, GitError::Updating));
        let (account, access) = self.guide_account(&accounts, chosen).await?;
        let github = match &account {
            None => Some(GuideProblem::NotConnected),
            Some(_) => token_problem(access.as_ref(), chosen.map(|l| &l.poll)),
        };
        let mut guide = PullRequestGuide {
            steps: vec![
                verdict(GuideStepId::Git, (!git).then_some(GuideProblem::GitMissing)),
                verdict(GuideStepId::Github, github),
            ],
            current: None,
            stopped: self.is_stopped(),
            account,
            missing_rights: access
                .as_ref()
                .map(|a| rights(a, RightState::Missing))
                .unwrap_or_default(),
            rights_unsure: access
                .as_ref()
                .is_some_and(|a| !rights(a, RightState::Unknown).is_empty()),
            repositories: looked
                .iter()
                .map(|l| GuideRepository {
                    id: l.repo.id,
                    name: l.repo.full_name(),
                    company_id: l.repo.company_id,
                    project_id: l.repo.project_id,
                    work_branch: l.settings.effective_work_branch(&l.repo),
                    local_path: l.repo.local_path.clone(),
                    opened: l.opened.is_some(),
                })
                .collect(),
            repository: chosen.map(|l| l.repo.id),
            employees: Vec::new(),
            finish: None,
            task: None,
            prepared: None,
            pull_request: None,
        };
        match chosen {
            None => {
                let nothing = Some(GuideProblem::NoRepository);
                guide.steps.push(verdict(GuideStepId::Repository, nothing));
                guide.steps.extend(
                    [
                        GuideStepId::Company,
                        GuideStepId::Employee,
                        GuideStepId::Finish,
                        GuideStepId::Task,
                        GuideStepId::PullRequest,
                    ]
                    .map(later),
                );
            }
            Some(l) => self.guide_work(l, &mut guide).await?,
        }
        guide.current = guide.steps.iter().find(|s| !s.done).map(|s| s.id);
        Ok(guide)
    }

    /// Repositories connected through one of `accounts`, newest first.
    async fn guide_repositories(&self, accounts: &[GitAccount]) -> CoreResult<Vec<Looked>> {
        let mut out = Vec::new();
        for view in self.repo_sync_list().await? {
            let repo = self.git.get_repository(view.repository_id).await?;
            if !accounts.iter().any(|a| Some(a.id) == repo.account_id) {
                continue;
            }
            let prepared = self.repo_pull_requests(&repo.id.to_string()).await?;
            let traces = self.git.trace().for_repository(repo.id, LISTED).await?;
            out.push(Looked {
                opened: opened(&prepared, traces),
                repo,
                settings: view.settings,
                poll: view.state,
                prepared,
            });
        }
        out.sort_by_key(|l| Reverse(l.repo.created_at));
        Ok(out)
    }

    /// The repository's account; before there is one, the first account that
    /// may do the work, else the first.
    async fn guide_account(
        &self,
        accounts: &[GitAccount],
        chosen: Option<&Looked>,
    ) -> CoreResult<(Option<GitAccount>, Option<AccountAccess>)> {
        let mut first = None;
        for a in accounts {
            if chosen.is_some_and(|l| l.repo.account_id != Some(a.id)) {
                continue;
            }
            let access = self.git.saved_account_access(a.id).await?;
            if token_problem(access.as_ref(), None).is_none() {
                return Ok((Some(a.clone()), access));
            }
            first.get_or_insert((a.clone(), access));
        }
        Ok(match first {
            Some((a, access)) => (Some(a), access),
            None => (None, None),
        })
    }

    /// The steps from the repository on.
    async fn guide_work(&self, l: &Looked, guide: &mut PullRequestGuide) -> CoreResult<()> {
        let folder = match &l.repo.local_path {
            None => Some(GuideProblem::NotDownloaded),
            Some(p) if !p.join(".git").exists() => Some(GuideProblem::FolderGone),
            Some(_) => None,
        };
        guide.steps.push(verdict(GuideStepId::Repository, folder));

        let task = self.guide_task(l).await?;
        let working = task.as_ref().is_some_and(|t| self.is_task_running(t.id));
        if let Some(company) = l.repo.company_id {
            guide.steps.push(verdict(GuideStepId::Company, None));
            guide.employees = self.guide_employees(company, &l.repo, !working).await?;
            let problem = if guide.employees.is_empty() {
                Some(GuideProblem::NobodyHired)
            } else if guide.employees.iter().all(|e| e.blocker.is_some()) {
                Some(GuideProblem::NobodyReady)
            } else if !l.settings.selected_for_agents {
                Some(GuideProblem::ClosedToEmployees)
            } else if !l.settings.allow_new_branches {
                Some(GuideProblem::NoNewBranches)
            } else {
                None
            };
            guide.steps.push(verdict(GuideStepId::Employee, problem));
        } else {
            let problem = if self.org.list_companies().await?.is_empty() {
                GuideProblem::NoCompany
            } else {
                GuideProblem::NoCompanyChosen
            };
            guide
                .steps
                .push(verdict(GuideStepId::Company, Some(problem)));
            guide.steps.push(later(GuideStepId::Employee));
        }

        let finish = self.finish_choice_of(&l.repo).await?;
        let not_chosen = (!finish.chosen).then_some(GuideProblem::NotChosen);
        guide.steps.push(verdict(GuideStepId::Finish, not_chosen));
        guide.finish = Some(finish);

        guide.pull_request = l.opened.as_ref().map(|(pr, _, _)| pr.clone());
        if guide.pull_request.is_none()
            && !working
            && let Some(t) = &task
        {
            guide.prepared = l
                .prepared
                .iter()
                .find(|p| p.proposal.task_id == Some(t.id))
                .cloned();
        }
        guide.steps.push(match &task {
            _ if guide.pull_request.is_some() || guide.prepared.is_some() => {
                verdict(GuideStepId::Task, None)
            }
            None => verdict(GuideStepId::Task, Some(GuideProblem::NoTask)),
            Some(_) if working => later(GuideStepId::Task),
            Some(t) => verdict(GuideStepId::Task, Some(self.guide_task_problem(t).await?)),
        });
        guide
            .steps
            .push(match (&guide.pull_request, &guide.prepared) {
                (Some(_), _) => verdict(GuideStepId::PullRequest, None),
                (None, None) => later(GuideStepId::PullRequest),
                (None, Some(p)) => verdict(
                    GuideStepId::PullRequest,
                    Some(match p.proposal.state {
                        ProposalState::Blocked => GuideProblem::Refused,
                        _ => GuideProblem::ReadyToOpen,
                    }),
                ),
            });
        if let Some(t) = task {
            let runs = self.engine.store().list_for_task(t.id).await?;
            guide.task = Some(GuideTask {
                run_id: runs.last().map(|r| r.id),
                working,
                error: self.work_error(t.id).map(|e| e.message),
                company_id: t.company,
                assignee: t.assignee,
                id: t.id,
                title: t.title,
            });
        }
        Ok(())
    }

    /// The task the guide follows: the one behind the opened pull request,
    /// else the newest that worked in the repository or is meant for it.
    async fn guide_task(&self, l: &Looked) -> CoreResult<Option<Task>> {
        if let Some((_, task, _)) = &l.opened {
            return Ok(match task {
                // It may have been deleted since.
                Some(id) => self.tasks.get_task(*id).await.ok(),
                None => None,
            });
        }
        let Some(company) = l.repo.company_id else {
            return Ok(None);
        };
        let rows = sqlx::query(
            "SELECT task_id FROM git_worktrees WHERE repository_id=?1 AND task_id IS NOT NULL
             UNION
             SELECT task_id FROM git_proposals WHERE repository_id=?1 AND task_id IS NOT NULL",
        )
        .bind(l.repo.id.to_string())
        .fetch_all(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        let worked: BTreeSet<String> = rows.iter().map(|r| r.get("task_id")).collect();
        let filter = TaskFilter {
            company: Some(company),
            ..TaskFilter::default()
        };
        let mut tasks = self.tasks.list_tasks(&filter).await?;
        tasks.retain(|t| t.status != TaskStatus::Cancelled);
        tasks.sort_by_key(|t| Reverse(t.created_at));
        for (i, t) in tasks.into_iter().enumerate() {
            if worked.contains(&t.id.to_string())
                || (i < RECENT_TASKS && self.place_repository(t.id).await? == Some(l.repo.id))
            {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    /// Why a task that nobody is working on has no pull request.
    async fn guide_task_problem(&self, t: &Task) -> CoreResult<GuideProblem> {
        Ok(match t.status {
            TaskStatus::Reviewing | TaskStatus::Testing | TaskStatus::Completed => {
                GuideProblem::TaskWithoutChanges
            }
            TaskStatus::Failed => GuideProblem::TaskFailed,
            _ if self.engine.store().list_for_task(t.id).await?.is_empty() => {
                GuideProblem::TaskNotStarted
            }
            _ => GuideProblem::TaskHeld,
        })
    }

    /// Everybody employed there. `ask_apps`: also start the agent apps they
    /// work through to ask whether they are signed in; left out while a task
    /// is being worked on, which would only slow it down.
    async fn guide_employees(
        &self,
        company: CompanyId,
        repo: &ConnectedRepo,
        ask_apps: bool,
    ) -> CoreResult<Vec<GuideEmployee>> {
        let no_ai = self.connected_pool().await?.available_models().is_empty();
        let trusted = self
            .ext_agent_repos(company)
            .await?
            .iter()
            .any(|r| r.repository_id == repo.id.to_string() && r.trusted);
        // Several employees may share an app; ask it once.
        let mut asked: Vec<(String, Option<GuideBlocker>)> = Vec::new();
        let mut out = Vec::new();
        for e in self.org.list_employees(company, false).await? {
            let app = match self.ext_agent_staffing(e.id).await? {
                None => None,
                Some(id) => Some(match self.ext_agent_spec(&id).await {
                    Ok((spec, saved, enabled)) => (id, Some(spec), saved && enabled),
                    // It was removed since.
                    Err(CoreError::NotFound { .. }) => (id, None, false),
                    Err(e) => return Err(e),
                }),
            };
            let mut blocker = self.guide_own_blocker(&e, app.is_some(), no_ai).await?;
            if blocker.is_none()
                && let Some((id, spec, on)) = &app
            {
                blocker = match spec {
                    None => Some(GuideBlocker::AppMissing),
                    Some(_) if !on => Some(GuideBlocker::AppOff),
                    Some(spec) => {
                        let known = match asked.iter().find(|(a, _)| a == id) {
                            Some((_, b)) => *b,
                            None if !ask_apps => None,
                            None => {
                                let b = app_blocker(&self.ext_agent_status(id).await?);
                                asked.push((id.clone(), b));
                                b
                            }
                        };
                        known.or((spec.runs_repo_config() && !trusted)
                            .then_some(GuideBlocker::RepositoryNotTrusted))
                    }
                };
            }
            out.push(GuideEmployee {
                id: e.id,
                name: e.name,
                title: e.title,
                app: app.map(|(id, spec, _)| spec.map_or(id, |s| s.display_name)),
                blocker,
            });
        }
        Ok(out)
    }

    /// What stands in the way whatever the repository and the app are like.
    async fn guide_own_blocker(
        &self,
        e: &Employee,
        through_app: bool,
        no_ai: bool,
    ) -> CoreResult<Option<GuideBlocker>> {
        if e.status == EmploymentStatus::Suspended || self.org.is_paused(e.id).await?.is_some() {
            return Ok(Some(GuideBlocker::Paused));
        }
        let tools = self.org.effective_tools(e.id).await?;
        if through_app {
            let has = |perm| tools.iter().any(|t| t == perm);
            return Ok(if !has(PERM_EXTERNAL_AGENT) {
                Some(GuideBlocker::AppNotAllowed)
            } else if !has(PERM_CHANGE_FILES) {
                Some(GuideBlocker::FilesNotAllowed)
            } else {
                None
            });
        }
        let may = permissions_for(&tools);
        if !CODE_TOOLS.iter().all(|p| may.has(p)) {
            return Ok(Some(GuideBlocker::NoCodeTools));
        }
        Ok(no_ai.then_some(GuideBlocker::NoAi))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_git::service::{ReachableRepository, RightCheck};
    use chrono::Duration;

    fn access(at: DateTime<Utc>) -> AccountAccess {
        AccountAccess {
            token_kind: None,
            repositories: vec![ReachableRepository {
                full_name: "acme/widgets".into(),
                private: true,
            }],
            more: false,
            tried_on: None,
            rights: vec![RightCheck {
                right: TokenRight::Contents,
                state: RightState::Granted,
            }],
            checked_at: at,
        }
    }

    #[test]
    fn a_token_refused_since_the_last_check_is_said_until_it_is_checked_again() {
        let now = aai_core::now();
        let refused = PollState {
            auth_failures: 1,
            last_checked_at: Some(now),
            ..PollState::default()
        };
        let before = access(now - Duration::hours(1));
        let after = access(now + Duration::hours(1));
        assert_eq!(token_problem(Some(&before), None), None);
        let said = Some(GuideProblem::TokenRefused);
        assert_eq!(token_problem(Some(&before), Some(&refused)), said);
        assert_eq!(token_problem(None, Some(&refused)), said);
        assert_eq!(token_problem(Some(&after), Some(&refused)), None);
    }

    #[test]
    fn rights_and_reach_decide_and_an_unknown_right_does_not_block() {
        let mut a = access(aai_core::now());
        a.rights.push(RightCheck {
            right: TokenRight::PullRequests,
            state: RightState::Unknown,
        });
        // Only what this needs counts.
        a.rights.push(RightCheck {
            right: TokenRight::Issues,
            state: RightState::Missing,
        });
        assert_eq!(token_problem(Some(&a), None), None);
        a.rights[1].state = RightState::Missing;
        let missing = Some(GuideProblem::RightsMissing);
        assert_eq!(token_problem(Some(&a), None), missing);
        a.rights.clear();
        a.repositories.clear();
        let nothing = Some(GuideProblem::NothingReachable);
        assert_eq!(token_problem(Some(&a), None), nothing);
        assert_eq!(token_problem(None, None), Some(GuideProblem::NotChecked));
    }
}
