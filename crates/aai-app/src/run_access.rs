//! Who may look at a run, and the reads that need it.
//!
//! A run's transcript, its file changes (diffs), its rewind preview and
//! archived branches, and its report all show what an AI employee did inside
//! one company. They are read as `run.view` through
//! [`aai_security::SecurityService::require`], with the same resource and
//! company resolution the destructive run actions use (`run.rewind`,
//! `files.restore`): the run's own company, else its employee's. A user
//! limited to other companies is refused, and the refusal is audited there.
//! An allowed read writes nothing to the audit trail.
//!
//! Lists work differently: what the user may not see is left out
//! ([`ReadScope`]), not refused, and nothing is audited. The plain read
//! models (`task_view`, `agent_runs`, `approvals_pending`...) stay unchecked
//! for the application's own use; the desktop commands call the `_for`
//! versions here.

use crate::AppCore;
use crate::overlap::OverlapNotice;
use crate::rewind::undo_err;
use crate::views::{ApprovalView, RunSummary, TaskView};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runreport::RunReport;
use aai_security::{Action, Actor, Resource};
use aai_tools::ApprovalId;
use aai_undo::{RunChanges, RunInfo};
use std::collections::HashMap;

/// As many rows as the stores give for a list, read before the user's
/// companies are picked out, so a shorter page is still filled.
const SCAN: usize = 500;

/// Which companies' items one user may see in a list. The answer depends
/// only on the company, so each company is asked about once per list.
pub(crate) struct ReadScope<'a> {
    core: &'a AppCore,
    actor: &'a Actor,
    action: Action,
    known: HashMap<Option<CompanyId>, bool>,
}

impl ReadScope<'_> {
    /// Whether items of `company` are shown. Items of no company are shown
    /// only to users who cover every company.
    pub(crate) async fn shows(&mut self, company: Option<CompanyId>) -> CoreResult<bool> {
        if let Some(known) = self.known.get(&company) {
            return Ok(*known);
        }
        let resource = company.map_or(Resource::App, Resource::Company);
        let shown = self
            .core
            .security
            .authorize(self.actor, self.action, &resource)
            .await?
            .is_allowed();
        self.known.insert(company, shown);
        Ok(shown)
    }

    async fn shows_run(&mut self, run: &RunSummary) -> CoreResult<bool> {
        let company = match run.company_id {
            Some(c) => Some(c),
            None => self.core.run_company(run.id, run.employee_id).await?,
        };
        self.shows(company).await
    }
}

impl AppCore {
    pub(crate) fn read_scope<'a>(&'a self, actor: &'a Actor, action: Action) -> ReadScope<'a> {
        ReadScope {
            core: self,
            actor,
            action,
            known: HashMap::new(),
        }
    }

    /// Authorise `action` on `run_id`, whose employee is `employee`. Returns
    /// the run's company (for audit entries). Refusals are audited by the
    /// security service.
    pub(crate) async fn require_run(
        &self,
        actor: &Actor,
        action: Action,
        run_id: RunId,
        employee: EmployeeId,
    ) -> CoreResult<Option<CompanyId>> {
        let company = self.run_company(run_id, employee).await?;
        let resource = Resource::Run {
            company,
            run: Some(run_id),
        };
        self.security.require(actor, action, &resource).await?;
        Ok(company)
    }

    /// Authorise `actor` to read the run (`run.view`).
    pub(crate) async fn require_run_view(&self, actor: &Actor, run_id: RunId) -> CoreResult<()> {
        let run = self.engine.store().get(run_id).await?;
        self.require_run(actor, Action::RunView, run.id, run.employee_id)
            .await?;
        Ok(())
    }

    /// The files the run changed, with their diffs, for `actor`.
    pub async fn run_changes(&self, actor: &Actor, run_id: RunId) -> CoreResult<RunChanges> {
        let info = self.undo.run(run_id).await.map_err(undo_err)?;
        self.require_run(actor, Action::RunView, run_id, info.employee_id)
            .await?;
        self.undo.changes(run_id).await.map_err(undo_err)
    }

    /// The run's report (what was done, checked and left), for `actor`.
    pub async fn run_report(&self, actor: &Actor, run_id: RunId) -> CoreResult<RunReport> {
        self.require_run_view(actor, run_id).await?;
        Ok(aai_runreport::build(&self.db, run_id).await?)
    }

    /// [`AppCore::agent_runs`], without the runs `actor` may not view.
    pub async fn agent_runs_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        recent_finished: usize,
    ) -> CoreResult<Vec<RunSummary>> {
        let mut scope = self.read_scope(actor, Action::RunView);
        let scan = if recent_finished == 0 { 0 } else { SCAN };
        let (mut out, mut finished) = (Vec::new(), 0);
        for run in self.agent_runs(company, scan).await? {
            let ended = run.status.is_terminal();
            if (ended && finished == recent_finished) || !scope.shows_run(&run).await? {
                continue;
            }
            finished += usize::from(ended);
            out.push(run);
        }
        Ok(out)
    }

    /// Runs with file snapshots, newest first, that `actor` may view.
    pub async fn undo_recent_runs(&self, actor: &Actor, limit: usize) -> CoreResult<Vec<RunInfo>> {
        let mut scope = self.read_scope(actor, Action::RunView);
        let mut out = Vec::new();
        for info in self.undo.recent_runs(SCAN as u32).await.map_err(undo_err)? {
            if out.len() == limit {
                break;
            }
            let company = self.run_company(info.run_id, info.employee_id).await?;
            if scope.shows(company).await? {
                out.push(info);
            }
        }
        Ok(out)
    }

    /// Authorise `actor` to read the task (`task.view`).
    pub(crate) async fn require_task_view(&self, actor: &Actor, id: TaskId) -> CoreResult<()> {
        let resource = Resource::Task {
            company: self.tasks.get_task(id).await?.company,
            task: Some(id),
        };
        self.security
            .require(actor, Action::TaskView, &resource)
            .await?;
        Ok(())
    }

    /// Authorise `actor` to read the approval request (`approval.view`).
    pub(crate) async fn require_approval_view(
        &self,
        actor: &Actor,
        id: ApprovalId,
    ) -> CoreResult<()> {
        let request = self
            .tools
            .approvals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("approval request", id.to_string()))?;
        let resource = Resource::Approval {
            company: request.company_id,
            id: Some(id.to_string()),
        };
        self.security
            .require(actor, Action::ApprovalView, &resource)
            .await?;
        Ok(())
    }

    /// [`AppCore::work_overlaps`] for `actor` (`task.view` in the company):
    /// a notice quotes task titles and files.
    pub async fn work_overlaps_for(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<OverlapNotice>> {
        let resource = Resource::Task {
            company,
            task: None,
        };
        self.security
            .require(actor, Action::TaskView, &resource)
            .await?;
        self.work_overlaps(company).await
    }

    /// [`AppCore::task_view`] (with its runs, calls and approvals) for `actor`.
    pub async fn task_view_for(&self, actor: &Actor, id: TaskId) -> CoreResult<TaskView> {
        self.require_task_view(actor, id).await?;
        self.task_view(id).await
    }

    /// [`AppCore::approvals_pending`], without those `actor` may not view.
    pub async fn approvals_pending_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<ApprovalView>> {
        let all = self.approvals_pending(company).await?;
        self.approvals_shown(actor, all, usize::MAX).await
    }

    /// [`AppCore::approvals_decided`], without those `actor` may not view.
    pub async fn approvals_decided_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        limit: usize,
    ) -> CoreResult<Vec<ApprovalView>> {
        let all = self.approvals_decided(company, usize::MAX).await?;
        self.approvals_shown(actor, all, limit).await
    }

    async fn approvals_shown(
        &self,
        actor: &Actor,
        all: Vec<ApprovalView>,
        limit: usize,
    ) -> CoreResult<Vec<ApprovalView>> {
        let mut scope = self.read_scope(actor, Action::ApprovalView);
        let mut out = Vec::new();
        for view in all {
            if out.len() == limit {
                break;
            }
            if scope.shows(view.request.company_id).await? {
                out.push(view);
            }
        }
        Ok(out)
    }

    /// [`AppCore::reviews_pending`], without those `actor` may not view.
    pub async fn reviews_pending_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<TaskView>> {
        let mut scope = self.read_scope(actor, Action::TaskView);
        let mut out = Vec::new();
        for view in self.reviews_pending(company).await? {
            if scope.shows(Some(view.detail.task.company)).await? {
                out.push(view);
            }
        }
        Ok(out)
    }
}
