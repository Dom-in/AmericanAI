//! Starting and stopping a whole company's work at once (the team map's
//! Start / Stop).
//!
//! Stop asks every run of the company to pause after its step in flight and
//! marks the company stopped: until Start, no new work on its tasks begins,
//! whoever asks (the owner on a task, an automation). Start clears the mark
//! and starts work on every assigned task that is ready, in progress or
//! paused, one task per employee, within the company's concurrency limit.
//! Both are human decisions, authorised (`company.update`) and audited. The
//! emergency stop still overrides everything.

use crate::AppCore;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult, Refusal, RefusalCode};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{TaskFilter, TaskStatus};
use serde::Serialize;
use serde_json::json;
use std::collections::HashSet;

fn paused_key(company: CompanyId) -> String {
    format!("company_work_paused.{company}")
}

/// Whether a company's work is stopped, and how much of it is running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanyWorkState {
    pub company_id: CompanyId,
    pub paused: bool,
    pub running: usize,
}

/// A task Start did not start, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotStarted {
    pub task_id: TaskId,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanyStartReport {
    pub started: Vec<TaskId>,
    pub not_started: Vec<NotStarted>,
}

impl AppCore {
    pub async fn company_work_paused(&self, company: CompanyId) -> CoreResult<bool> {
        Ok(self
            .db
            .settings()
            .get::<bool>(&paused_key(company))
            .await?
            .unwrap_or(false))
    }

    /// Refuse new work for a stopped company (used by `start_task_work`).
    pub(crate) async fn ensure_company_running(&self, company: CompanyId) -> CoreResult<()> {
        if self.company_work_paused(company).await? {
            let name = self.org.get_company(company).await?.name;
            return Err(Refusal::new(
                RefusalCode::CompanyStopped,
                format!(
                    "work for {name} is stopped; press Start on its team map to let it continue"
                ),
            )
            .fact("company", name)
            .about("company", company)
            .into());
        }
        Ok(())
    }

    pub async fn company_work_state(&self, company: CompanyId) -> CoreResult<CompanyWorkState> {
        self.org.get_company(company).await?;
        Ok(CompanyWorkState {
            company_id: company,
            paused: self.company_work_paused(company).await?,
            running: self
                .work_running()
                .iter()
                .filter(|w| w.company_id == company)
                .count(),
        })
    }

    /// Stop the company's work: running work pauses after its step in flight
    /// and nothing new starts until [`AppCore::company_work_start`].
    pub async fn company_work_stop(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyWorkState> {
        self.org.get_company(company).await?;
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "work": "stop" }),
            )
            .await?;
        self.db.settings().set(&paused_key(company), &true).await?;
        let running: Vec<TaskId> = self
            .work_running()
            .into_iter()
            .filter(|w| w.company_id == company)
            .map(|w| w.task_id)
            .collect();
        for task in running {
            match self.dispatcher.open_run(task).await? {
                Some(run) => {
                    if let Err(e) = self.stop_run(run.id).await {
                        // Ended on its own in between: nothing left to stop.
                        tracing::debug!(task = %task, error = %e, "work ended before it was asked to stop");
                    }
                }
                None => self.request_stop_before_run(task),
            }
        }
        self.company_work_state(company).await
    }

    /// Let the company work again and start every assigned task that can
    /// start now. What could not start is reported with the reason.
    pub async fn company_work_start(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyStartReport> {
        self.org.get_company(company).await?;
        self.ensure_running()?;
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "work": "start" }),
            )
            .await?;
        self.db.settings().set(&paused_key(company), &false).await?;
        let filter = TaskFilter {
            company: Some(company),
            statuses: vec![
                TaskStatus::InProgress,
                TaskStatus::Paused,
                TaskStatus::Assigned,
                TaskStatus::Ready,
            ],
            ..Default::default()
        };
        let mut tasks = self.tasks.list_tasks(&filter).await?;
        // Work already under way first.
        tasks.sort_by_key(|t| !matches!(t.status, TaskStatus::InProgress | TaskStatus::Paused));
        let mut busy: HashSet<_> = self
            .work_running()
            .into_iter()
            .filter_map(|w| w.employee_id)
            .collect();
        let mut report = CompanyStartReport {
            started: Vec::new(),
            not_started: Vec::new(),
        };
        for task in tasks {
            let Some(assignee) = task.assignee else {
                continue;
            };
            if self.is_task_running(task.id) {
                continue;
            }
            if busy.contains(&assignee) {
                report.not_started.push(NotStarted {
                    task_id: task.id,
                    title: task.title,
                    reason: "its assignee is already working on another task".into(),
                });
                continue;
            }
            match self.start_task_work(task.id).await {
                Ok(_) => {
                    busy.insert(assignee);
                    report.started.push(task.id);
                }
                Err(e) => report.not_started.push(NotStarted {
                    task_id: task.id,
                    title: task.title,
                    reason: e.to_string(),
                }),
            }
        }
        Ok(report)
    }
}
