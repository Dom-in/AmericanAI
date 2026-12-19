//! The quiet-run indicator (CR-13, `crates/aai-org/PAUSE_WIRING.md` §3).
//!
//! **Display only.** A run's quiet level tells the owner how long it has gone
//! without progress; nothing here or anywhere else cancels, pauses, retries
//! or reassigns a run because of it.
//!
//! Progress is the run's last saved step (the engine saves the run at every
//! checkpoint, model turn and tool result) or the start of the current
//! worker, whichever is later.

use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_org::{QuietLevel, QuietThresholds};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// One task being worked on, with how long it has been quiet.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuietRun {
    pub task_id: TaskId,
    pub task_title: String,
    pub employee_id: Option<EmployeeId>,
    pub run_id: Option<RunId>,
    pub last_progress: DateTime<Utc>,
    pub level: QuietLevel,
}

/// The company's running work with its quiet levels, and the thresholds used,
/// so the screen can re-evaluate the levels between refreshes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuietRuns {
    pub thresholds: QuietThresholds,
    pub evaluated_at: DateTime<Utc>,
    pub runs: Vec<QuietRun>,
}

impl AppCore {
    /// The quiet level of every task of `company` being worked on now, at
    /// `now`, quietest first. Reads only; changes nothing.
    pub async fn quiet_runs(
        &self,
        company: CompanyId,
        now: DateTime<Utc>,
    ) -> CoreResult<QuietRuns> {
        let thresholds = self.org.quiet_thresholds(company).await?;
        let mut runs = Vec::new();
        for work in self
            .work_running()
            .into_iter()
            .filter(|w| w.company_id == company)
        {
            let run = self.dispatcher.open_run(work.task_id).await?;
            let last_progress = run
                .as_ref()
                .map_or(work.started_at, |r| r.updated_at.max(work.started_at));
            runs.push(QuietRun {
                task_id: work.task_id,
                task_title: work.task_title,
                employee_id: work.employee_id,
                run_id: run.map(|r| r.id),
                last_progress,
                level: thresholds.classify(last_progress, now),
            });
        }
        runs.sort_by_key(|r| r.last_progress);
        Ok(QuietRuns {
            thresholds,
            evaluated_at: now,
            runs,
        })
    }
}
