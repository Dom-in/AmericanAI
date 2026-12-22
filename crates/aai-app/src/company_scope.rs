//! Reads that show one company's content, limited to the companies a user
//! may see. Two shapes, both decided by the role matrix and the user's
//! company scope in [`aai_security`]:
//!
//! * A read of one thing (a company, employee, task, project or plan) goes
//!   through [`AppCore::reading`]: it finds the thing's company, refuses and
//!   audits when that is outside the user's scope, and otherwise hands back
//!   the core to read from.
//! * A list across companies (Home, the status bar, the activity log,
//!   search) leaves out what the user may not see, counts included, and
//!   refuses nothing. Those are the `_for` reads here.
//!
//! Runs and what they changed, approvals and reviews are in `run_access`.

use crate::AppCore;
use crate::activity::{ActivityPage, ActivityQuery};
use crate::plan_first::PlanScope;
use crate::safety::HeldWork;
use crate::search::{GlobalSearchQuery, GlobalSearchResults};
use crate::views::{Briefing, TaskBrief, WorkCounts};
use crate::work::ActiveWork;
use aai_automation::{WorkflowId, WorkflowRunId};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_org::Company;
use aai_planner::PlanSessionId;
use aai_security::{Action, Actor, Resource};
use aai_tasks::TaskStatus;
use aai_tools::ApprovalId;
use chrono::{DateTime, Utc};
use std::collections::HashSet;

/// One thing a user asks to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readable {
    /// A company itself: its organisation, settings and state.
    Company(CompanyId),
    /// Any of a company's tasks, projects and plans.
    CompanyWork(CompanyId),
    Employee(EmployeeId),
    Task(TaskId),
    Project(ProjectId),
    Plan(PlanSessionId),
    /// A held tool call.
    Approval(ApprovalId),
    /// A connected repository: its project's company, or every company when
    /// it belongs to no project.
    Repository(RepositoryId),
    /// An automation: its company's, or every company's when it has none.
    Automation(WorkflowId),
    /// One run of an automation, the same way.
    AutomationRun(WorkflowRunId),
    /// Figures over every company at once: anyone whose scope covers every
    /// company, in a role that may view companies.
    EveryCompany,
    /// What is the owner's own: the assistant, model chats, the digest and
    /// usage. Owner and admin only (`owner_data.view`), whatever the scope.
    OwnerData,
}

impl Readable {
    /// A connected repository named by its id in text, as the repository
    /// commands take it.
    pub fn repository(id: &str) -> CoreResult<Self> {
        id.parse()
            .map(Self::Repository)
            .map_err(|_| CoreError::Invalid(format!("'{id}' is not a repository id")))
    }

    /// The work of `company`, or of every company when none is named.
    pub fn work_of(company: Option<CompanyId>) -> Self {
        company.map_or(Self::EveryCompany, Self::CompanyWork)
    }
}

impl From<PlanScope> for Readable {
    fn from(scope: PlanScope) -> Self {
        match scope {
            PlanScope::Company(c) => Self::Company(c),
            PlanScope::Employee(e) => Self::Employee(e),
            PlanScope::Task(t) => Self::Task(t),
        }
    }
}

/// The companies a list may show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShownCompanies {
    /// Every company, and what belongs to none.
    All,
    Only(HashSet<CompanyId>),
}

impl ShownCompanies {
    pub(crate) fn has(&self, company: Option<CompanyId>) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => company.is_some_and(|c| ids.contains(&c)),
        }
    }
}

impl AppCore {
    /// Authorise `actor` to read `what` and return the core to read it from.
    /// A refusal is audited by the security service and says nothing about
    /// the thing or its company.
    pub async fn reading(&self, actor: &Actor, what: Readable) -> CoreResult<&AppCore> {
        let work = |company| Resource::Task {
            company,
            task: None,
        };
        let (action, resource) = match what {
            Readable::Company(c) => (Action::CompanyView, Resource::Company(c)),
            Readable::CompanyWork(c) => (Action::TaskView, work(c)),
            Readable::Employee(e) => {
                let resource = Resource::Employee {
                    company: self.org.get_employee(e).await?.company_id,
                    employee: Some(e),
                };
                (Action::EmployeeView, resource)
            }
            Readable::Task(t) => {
                self.require_task_view(actor, t).await?;
                return Ok(self);
            }
            Readable::Approval(id) => {
                self.require_approval_view(actor, id).await?;
                return Ok(self);
            }
            Readable::Project(p) => {
                let company = self.tasks.get_project(p).await?.company;
                (Action::TaskView, work(company))
            }
            Readable::Plan(id) => {
                let company = self.planner.session(id).await?.company;
                (Action::TaskView, work(company))
            }
            Readable::Repository(r) => {
                let company = self.git.get_repository(r).await?.company_id;
                (
                    Action::CompanyView,
                    company.map_or(Resource::App, Resource::Company),
                )
            }
            Readable::Automation(id) => {
                let company = self.automation_company(id).await?;
                (
                    Action::CompanyView,
                    company.map_or(Resource::App, Resource::Company),
                )
            }
            Readable::AutomationRun(id) => {
                let company = self.automation.get_run(id).await?.run.company;
                (
                    Action::CompanyView,
                    company.map_or(Resource::App, Resource::Company),
                )
            }
            Readable::EveryCompany => (Action::CompanyView, Resource::App),
            Readable::OwnerData => (Action::OwnerDataView, Resource::App),
        };
        self.security.require(actor, action, &resource).await?;
        Ok(self)
    }

    /// The companies whose items `actor` may see in a list read as `action`.
    async fn shown_companies(&self, actor: &Actor, action: Action) -> CoreResult<ShownCompanies> {
        let mut scope = self.read_scope(actor, action);
        if scope.shows(None).await? {
            return Ok(ShownCompanies::All);
        }
        let mut ids = HashSet::new();
        for company in self.org.list_companies().await? {
            if scope.shows(Some(company.id)).await? {
                ids.insert(company.id);
            }
        }
        Ok(ShownCompanies::Only(ids))
    }

    /// The companies `actor` may view.
    pub async fn companies_for(&self, actor: &Actor) -> CoreResult<Vec<Company>> {
        let shown = self.shown_companies(actor, Action::CompanyView).await?;
        let mut companies = self.org.list_companies().await?;
        companies.retain(|c| shown.has(Some(c.id)));
        Ok(companies)
    }

    /// [`AppCore::briefing`] with the companies `actor` may view.
    pub async fn briefing_for(&self, actor: &Actor) -> CoreResult<Briefing> {
        let shown = self.shown_companies(actor, Action::CompanyView).await?;
        let mut b = self.briefing().await?;
        if shown == ShownCompanies::All {
            return Ok(b);
        }
        b.companies.retain(|c| shown.has(Some(c.id)));
        b.pending_approvals
            .retain(|a| shown.has(a.request.company_id));
        for tasks in [
            &mut b.reviewing_tasks,
            &mut b.blocked_tasks,
            &mut b.failed_tasks,
        ] {
            tasks.retain(|t| shown.has(Some(t.company_id)));
        }
        b.waiting_runs.retain(|r| shown.has(r.company_id));
        b.working.retain(|r| shown.has(r.company_id));
        let mut errors = Vec::new();
        for e in std::mem::take(&mut b.work_errors) {
            match self.tasks.get_task(e.task_id).await {
                Ok(task) if shown.has(Some(task.company)) => errors.push(e),
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(task = %e.task_id, error = %err, "a work error's company is unknown; not shown to a limited user");
                }
            }
        }
        b.work_errors = errors;
        // What the start-up recovery did covers every company.
        b.recovery = None;
        Ok(b)
    }

    /// [`AppCore::work_counts`] over the companies `actor` may view.
    pub async fn work_counts_for(&self, actor: &Actor) -> CoreResult<WorkCounts> {
        let shown = self.shown_companies(actor, Action::TaskView).await?;
        if shown == ShownCompanies::All {
            return self.work_counts().await;
        }
        let pending = self.tools.approvals().list_pending(None).await?;
        let launches = self.ext_agents.store.pending_approvals().await?;
        let waiting = self.engine.waiting_for_resources().await?;
        let mut counts = WorkCounts {
            working: self.running_in(&shown).len(),
            pending_approvals: pending.iter().filter(|r| shown.has(r.company_id)).count()
                + launches
                    .iter()
                    .filter(|a| shown.has(Some(a.company_id)))
                    .count(),
            reviewing_tasks: 0,
            blocked_tasks: 0,
            waiting_runs: waiting.iter().filter(|r| shown.has(r.company_id)).count(),
        };
        if let ShownCompanies::Only(ids) = &shown {
            for id in ids {
                let tasks = self
                    .tasks
                    .list_tasks(&aai_tasks::TaskFilter::company(*id))
                    .await?;
                let with = |s: TaskStatus| tasks.iter().filter(|t| t.status == s).count();
                let accepted = self.accepted_awaiting_merge(Some(*id)).await?.len();
                counts.reviewing_tasks += with(TaskStatus::Reviewing).saturating_sub(accepted);
                counts.blocked_tasks += with(TaskStatus::Blocked);
            }
        }
        Ok(counts)
    }

    fn running_in(&self, shown: &ShownCompanies) -> Vec<ActiveWork> {
        let mut running = self.work_running();
        running.retain(|w| shown.has(Some(w.company_id)));
        running
    }

    /// [`AppCore::work_running`] in the companies `actor` may view.
    pub async fn work_running_for(&self, actor: &Actor) -> CoreResult<Vec<ActiveWork>> {
        let shown = self.shown_companies(actor, Action::TaskView).await?;
        Ok(self.running_in(&shown))
    }

    /// [`AppCore::work_held`] in the companies `actor` may view.
    pub async fn work_held_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<HeldWork>> {
        let shown = self.shown_companies(actor, Action::TaskView).await?;
        let mut held = self.work_held(company);
        held.retain(|h| shown.has(Some(h.company_id)));
        Ok(held)
    }

    /// [`AppCore::tasks_completed_since`] in the companies `actor` may view.
    pub async fn tasks_completed_since_for(
        &self,
        actor: &Actor,
        since: DateTime<Utc>,
    ) -> CoreResult<Vec<TaskBrief>> {
        let shown = self.shown_companies(actor, Action::TaskView).await?;
        let mut done = self.tasks_completed_since(since).await?;
        done.retain(|t| shown.has(Some(t.company_id)));
        Ok(done)
    }

    /// [`AppCore::activity`] of the companies `actor` may view.
    pub async fn activity_for(&self, actor: &Actor, q: ActivityQuery) -> CoreResult<ActivityPage> {
        let shown = self.shown_companies(actor, Action::CompanyView).await?;
        self.activity_shown(q, &shown).await
    }

    /// [`AppCore::global_search`] in the companies `actor` may view.
    pub async fn global_search_for(
        &self,
        actor: &Actor,
        q: GlobalSearchQuery,
    ) -> CoreResult<GlobalSearchResults> {
        let shown = self.shown_companies(actor, Action::CompanyView).await?;
        self.search_shown(q, &shown).await
    }
}
