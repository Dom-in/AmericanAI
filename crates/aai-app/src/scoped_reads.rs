//! The remaining lists that show more than one company's items, limited to
//! the companies a user may see: automations and their runs, held steps,
//! incidents and schedules; connected repositories; notifications.
//!
//! Same rule as [`crate::company_scope`]: a list leaves out what the user
//! may not see and refuses nothing; an item of no company is shown only to
//! users who cover every company. A read of one automation or run goes
//! through [`AppCore::reading`] with [`crate::Readable::Automation`] or
//! [`crate::Readable::AutomationRun`].

use crate::AppCore;
use crate::automations::calendar::ScheduleCalendar;
use crate::automations::github::GitHubWatchView;
use crate::automations::{AutomationRunView, AutomationView};
use aai_automation::{Incident, PendingApproval, WorkflowId};
use aai_comms::{Notification, NotificationFilter, NotificationId};
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_reposync::RepoSyncView;
use aai_security::{Action, Actor, Resource};
use std::collections::HashMap;

/// Rows read before a limited user's are picked out of a list.
const SCAN: u32 = 500;

impl AppCore {
    /// The company an automation belongs to, if any.
    pub(crate) async fn automation_company(&self, id: WorkflowId) -> CoreResult<Option<CompanyId>> {
        Ok(self.automation.get(id).await?.spec.company)
    }

    /// [`AppCore::automations_list`] with what `actor` may see.
    pub async fn automations_list_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<AutomationView>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        let mut out = Vec::new();
        for a in self.automations_list(company).await? {
            if scope.shows(a.workflow.spec.company).await? {
                out.push(a);
            }
        }
        Ok(out)
    }

    /// [`AppCore::automation_runs`] with what `actor` may see.
    pub async fn automation_runs_for(
        &self,
        actor: &Actor,
        workflow: Option<WorkflowId>,
        limit: u32,
    ) -> CoreResult<Vec<AutomationRunView>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        if scope.shows(None).await? {
            return self.automation_runs(workflow, limit).await;
        }
        let mut out = Vec::new();
        for r in self.automation_runs(workflow, SCAN).await? {
            if scope.shows(r.run.company).await? {
                out.push(r);
            }
        }
        out.truncate(limit.clamp(1, 200) as usize);
        Ok(out)
    }

    /// [`AppCore::automation_approvals`] with what `actor` may see.
    pub async fn automation_approvals_for(
        &self,
        actor: &Actor,
    ) -> CoreResult<Vec<PendingApproval>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        let mut out = Vec::new();
        for p in self.automation_approvals().await? {
            if scope.shows(p.run.company).await? {
                out.push(p);
            }
        }
        Ok(out)
    }

    /// Incidents of every automation `actor` may see.
    pub async fn automation_incidents_for(
        &self,
        actor: &Actor,
        open_only: bool,
        limit: u32,
    ) -> CoreResult<Vec<Incident>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        if scope.shows(None).await? {
            return Ok(self.automation.incidents(None, open_only, limit).await?);
        }
        let mut companies: HashMap<WorkflowId, Option<CompanyId>> = HashMap::new();
        let mut out = Vec::new();
        for i in self.automation.incidents(None, open_only, SCAN).await? {
            let company = match companies.get(&i.workflow_id) {
                Some(c) => *c,
                None => {
                    let c = self.automation_company(i.workflow_id).await?;
                    companies.insert(i.workflow_id, c);
                    c
                }
            };
            if scope.shows(company).await? {
                out.push(i);
            }
        }
        out.truncate(limit as usize);
        Ok(out)
    }

    /// [`AppCore::schedule_calendar`] with the schedules `actor` may see.
    pub async fn schedule_calendar_for(
        &self,
        actor: &Actor,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
    ) -> CoreResult<ScheduleCalendar> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        let mut calendar = self.schedule_calendar(from, to).await?;
        let mut kept = Vec::with_capacity(calendar.schedules.len());
        for s in std::mem::take(&mut calendar.schedules) {
            if scope.shows(s.company_id).await? {
                kept.push(s);
            }
        }
        calendar.schedules = kept;
        Ok(calendar)
    }

    /// [`AppCore::github_watches`] of the automations `actor` may see.
    pub async fn github_watches_for(&self, actor: &Actor) -> CoreResult<Vec<GitHubWatchView>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        let mut out = Vec::new();
        for w in self.github_watches().await? {
            let company = self.automation_company(w.workflow_id).await?;
            if scope.shows(company).await? {
                out.push(w);
            }
        }
        Ok(out)
    }

    /// The company a connected repository belongs to: its project's.
    pub(crate) async fn repository_company(
        &self,
        id: aai_git::RepositoryId,
    ) -> CoreResult<Option<CompanyId>> {
        Ok(match self.git.get_repository(id).await?.project_id {
            Some(p) => Some(self.tasks.get_project(p).await?.company),
            None => None,
        })
    }

    /// [`AppCore::repo_sync_list`] with the repositories `actor` may see.
    pub async fn repo_sync_list_for(&self, actor: &Actor) -> CoreResult<Vec<RepoSyncView>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        if scope.shows(None).await? {
            return self.repo_sync_list().await;
        }
        let mut out = Vec::new();
        for r in self.repo_sync_list().await? {
            let company = self.repository_company(r.repository_id).await?;
            if scope.shows(company).await? {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// The company a notification is about: the one it names, else that of
    /// its employee, task or project. `None` when it names none of them or
    /// they are gone.
    async fn notification_company(&self, n: &Notification) -> Option<CompanyId> {
        let e = &n.entities;
        if let Some(c) = e.company {
            return Some(c);
        }
        if let Some(id) = e.employee
            && let Ok(emp) = self.org.get_employee(id).await
        {
            return Some(emp.company_id);
        }
        if let Some(id) = e.task
            && let Ok(task) = self.tasks.get_task(id).await
        {
            return Some(task.company);
        }
        if let Some(id) = e.project
            && let Ok(p) = self.tasks.get_project(id).await
        {
            return Some(p.company);
        }
        None
    }

    /// Notifications `actor` may see. With `filter.limit`, after picking.
    pub async fn notifications_for(
        &self,
        actor: &Actor,
        filter: &NotificationFilter,
    ) -> CoreResult<Vec<Notification>> {
        let mut scope = self.read_scope(actor, Action::CompanyView);
        if scope.shows(None).await? {
            return Ok(self.notifications.list(filter).await?);
        }
        let wanted = match filter.limit {
            0 => 50,
            n => n.min(SCAN),
        } as usize;
        let wide = NotificationFilter {
            limit: SCAN,
            offset: 0,
            ..filter.clone()
        };
        let mut out = Vec::new();
        for n in self.notifications.list(&wide).await? {
            let company = self.notification_company(&n).await;
            if company.is_some() && scope.shows(company).await? {
                out.push(n);
            }
        }
        let skip = (filter.offset as usize).min(out.len());
        out.drain(..skip);
        out.truncate(wanted);
        Ok(out)
    }

    /// Unread notifications `actor` may see.
    pub async fn notifications_unread_for(&self, actor: &Actor) -> CoreResult<u64> {
        if self
            .read_scope(actor, Action::CompanyView)
            .shows(None)
            .await?
        {
            return Ok(self.notifications.unread_count().await?);
        }
        let filter = NotificationFilter {
            unread_only: true,
            limit: SCAN,
            ..Default::default()
        };
        Ok(self.notifications_for(actor, &filter).await?.len() as u64)
    }

    /// Mark one notification read, when `actor` may see it. A refusal is
    /// audited and names nothing.
    pub async fn notification_mark_read_for(
        &self,
        actor: &Actor,
        id: NotificationId,
    ) -> CoreResult<Notification> {
        let n = self.notifications.get(id).await?;
        let resource = self
            .notification_company(&n)
            .await
            .map_or(Resource::App, Resource::Company);
        self.security
            .require(actor, Action::CompanyView, &resource)
            .await?;
        Ok(self.notifications.mark_read(id).await?)
    }

    /// Mark every notification `actor` may see as read. Returns how many.
    pub async fn notifications_mark_all_read_for(&self, actor: &Actor) -> CoreResult<u64> {
        if self
            .read_scope(actor, Action::CompanyView)
            .shows(None)
            .await?
        {
            return Ok(self.notifications.mark_all_read().await?);
        }
        let filter = NotificationFilter {
            unread_only: true,
            limit: SCAN,
            ..Default::default()
        };
        let mut marked = 0;
        for n in self.notifications_for(actor, &filter).await? {
            self.notifications.mark_read(n.id).await?;
            marked += 1;
        }
        Ok(marked)
    }
}
