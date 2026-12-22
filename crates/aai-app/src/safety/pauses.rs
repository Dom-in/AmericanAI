//! Owner pauses in the work loop (see `crates/aai-org/PAUSE_WIRING.md`).
//!
//! The application drives work through [`AppCore::start_task_work`] (the
//! owner, automations' `task.start`, startup recovery and retries all go
//! through it), so that is where the pick-up check sits:
//!
//! * before work starts or resumes, the assignee's pause is checked (fail
//!   closed: an error holds the work too) and recorded on the shared
//!   [`aai_workforce::PauseBoard`]. Held work is refused with the reason, left
//!   exactly as it is, listed by [`AppCore::work_held`] and announced once in
//!   Activity (`TaskUpdated`, change `held_by_pause`);
//! * the engine's run control consults the same board between steps, so work
//!   already running when a pause starts is parked after its current step,
//!   checkpoint kept ([`AppCore::pause_work`] refreshes the board at once);
//! * [`AppCore::resume_work`] lifts the pause and starts again the work it
//!   held, from where it was.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, Refusal, RefusalCode};
use aai_org::{PauseRecord, PauseScope};
use aai_security::Actor;
use aai_tasks::{Task, TaskFilter, TaskStatus};
use aai_workforce::{PauseHold, check_pause, parked_by_pause};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeSet;

/// A task whose work was not started because an owner pause holds its assignee.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeldWork {
    pub task_id: TaskId,
    pub task_title: String,
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    /// "department paused by the owner: <reason>", or the failed check.
    pub reason: String,
    /// The pause check itself failed; the work was held to be safe.
    pub check_failed: bool,
    pub since: DateTime<Utc>,
}

/// One task [`AppCore::resume_work`] tried to start again.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResumedWork {
    pub task_id: TaskId,
    /// The unfinished run it continues, if it had one.
    pub run_id: Option<RunId>,
    pub started: bool,
    pub error: Option<String>,
}

/// Why the pause holds the task, with the place where the pause is lifted.
pub(crate) fn pause_refusal(hold: &PauseHold, task: &Task) -> CoreError {
    let message = format!("work on \"{}\" is held: {}", task.title, hold.describe());
    match hold {
        PauseHold::Paused(why) => {
            let (code, what, id) = match why.scope {
                PauseScope::Company(id) => (RefusalCode::CompanyPaused, "company", id.to_string()),
                PauseScope::Department(id) => {
                    (RefusalCode::DepartmentPaused, "department", id.to_string())
                }
                PauseScope::Employee(id) => {
                    (RefusalCode::EmployeePaused, "employee", id.to_string())
                }
            };
            Refusal::new(code, message).about(what, id).into()
        }
        PauseHold::CheckFailed(_) => CoreError::Conflict(message),
    }
}

impl AppCore {
    /// The pick-up check: `Err(Conflict)` with the reason when an owner pause
    /// holds `assignee` (or the check failed). Nothing about the task changes.
    pub(crate) async fn hold_if_paused(&self, task: &Task, assignee: EmployeeId) -> CoreResult<()> {
        let Some(hold) = check_pause(&self.org, &self.pauses, assignee).await else {
            self.work.release_held(task.id);
            return Ok(());
        };
        let held = HeldWork {
            task_id: task.id,
            task_title: task.title.clone(),
            company_id: task.company,
            employee_id: assignee,
            reason: hold.describe(),
            check_failed: matches!(hold, PauseHold::CheckFailed(_)),
            since: aai_core::now(),
        };
        if self.work.note_held(held.clone()) {
            self.bus.publish(Event::new(
                EventKind::TaskUpdated,
                format!("Work on \"{}\" is held: {}", task.title, held.reason),
                json!({
                    "task_id": task.id, "company_id": task.company, "employee_id": assignee,
                    "change": "held_by_pause", "reason": held.reason, "check_failed": held.check_failed,
                }),
            ));
        }
        Err(pause_refusal(&hold, task))
    }

    /// Work held by a pause right now, oldest first; one company or all.
    pub fn work_held(&self, company: Option<CompanyId>) -> Vec<HeldWork> {
        self.work.held(company)
    }

    /// Pause `scope` as the owner (aai-org authorises the actor), then make
    /// running work of the employees it covers stop after its current step.
    pub async fn pause_work(
        &self,
        scope: PauseScope,
        reason: &str,
        actor: &Actor,
    ) -> CoreResult<PauseRecord> {
        let record = self.org.pause(scope, reason, actor).await?;
        self.refresh_running_pauses().await;
        Ok(record)
    }

    /// Resume `scope` as the owner, then start again the work the pause held
    /// (each still checked: another pause may cover it).
    pub async fn resume_work(
        &self,
        scope: PauseScope,
        note: &str,
        actor: &Actor,
    ) -> CoreResult<(PauseRecord, Vec<ResumedWork>)> {
        let record = self.org.resume(scope, note, actor).await?;
        self.refresh_running_pauses().await;
        let attempts = if self.is_stopped() {
            Vec::new()
        } else {
            self.restart_released(record.company_id).await?
        };
        Ok((record, attempts))
    }

    /// Re-check the assignees of running work so the engine parks or keeps
    /// their runs at the next step boundary (fail closed).
    pub(crate) async fn refresh_running_pauses(&self) {
        let employees: BTreeSet<EmployeeId> = self
            .work_running()
            .into_iter()
            .filter_map(|w| w.employee_id)
            .collect();
        for e in employees {
            check_pause(&self.org, &self.pauses, e).await;
        }
    }

    /// Tasks of `company` held at pick-up or parked by a pause, started again.
    async fn restart_released(&self, company: CompanyId) -> CoreResult<Vec<ResumedWork>> {
        let mut tasks: BTreeSet<TaskId> = self
            .work_held(Some(company))
            .into_iter()
            .map(|h| h.task_id)
            .collect();
        let mut filter = TaskFilter::default()
            .with_status(TaskStatus::Waiting)
            .with_status(TaskStatus::InProgress);
        filter.company = Some(company);
        for t in self.tasks.list_tasks(&filter).await? {
            if let Some(run) = self.dispatcher.open_run(t.id).await?
                && parked_by_pause(&run)
            {
                tasks.insert(t.id);
            }
        }
        let mut out = Vec::new();
        for task in tasks {
            if self.is_task_running(task) {
                continue;
            }
            let run = self.dispatcher.open_run(task).await?.map(|r| r.id);
            let attempt = match self.start_task_work(task).await {
                Ok(_) => (true, None),
                Err(e) => (false, Some(e.to_string())),
            };
            out.push(ResumedWork {
                run_id: run,
                task_id: task,
                started: attempt.0,
                error: attempt.1,
            });
        }
        Ok(out)
    }
}
