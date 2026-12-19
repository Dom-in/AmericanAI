//! The run report attached to the task when a run ends (aai-runreport
//! README "Wiring notes" step 1).
//!
//! [`RunReportHooks`] wraps the dispatcher's preparer chain. After the inner
//! preparers have finished, when the run has ended (completed or failed) and
//! works on a task, the fact-based run report is built from the records and
//! attached to the task's result before the dispatcher settles the task: the
//! checks with a known outcome as general evidence (`criterion_index: None`),
//! a completion report if the task has none yet, and a "Run report"
//! deliverable pointing at the run (`run:<id>`). The dispatcher keeps these
//! fields when it records the employee's summary.
//!
//! It cannot change how the run ended; a failure is logged with the
//! run id and the run report command still builds the report on demand.

use aai_core::CoreResult;
use aai_runtime::Run;
use aai_tasks::{Deliverable, TaskResult, TaskService};
use aai_workforce::RunPreparer;
use async_trait::async_trait;
use std::sync::Arc;

/// Kind of the deliverable that points at a run's report.
pub const RUN_REPORT_KIND: &str = "run_report";

pub struct RunReportHooks {
    inner: Arc<dyn RunPreparer>,
    db: aai_storage::Db,
    tasks: TaskService,
}

impl RunReportHooks {
    /// `tasks` must act as the system: only the system, the owner or a
    /// manager may add evidence to a task.
    pub fn new(inner: Arc<dyn RunPreparer>, db: aai_storage::Db, tasks: TaskService) -> Self {
        Self { inner, db, tasks }
    }

    /// Build the run report and add it to the task's result.
    pub async fn attach_report(&self, run: &Run) -> CoreResult<()> {
        let Some(task_id) = run.task_id else {
            return Ok(());
        };
        let report = aai_runreport::build(&self.db, run.id).await?;
        let task = self.tasks.get_task(task_id).await?;
        let stored = task.result.unwrap_or_default();
        let location = format!("run:{}", run.id);
        let mut deliverables = stored.deliverables.clone();
        if !deliverables.iter().any(|d| d.location == location) {
            deliverables.push(Deliverable {
                name: "Run report".into(),
                kind: RUN_REPORT_KIND.into(),
                location,
            });
        }
        let incoming = TaskResult {
            evidence: report.check_evidence(),
            completion_report: stored
                .completion_report
                .is_none()
                .then(|| report.completion_report()),
            deliverables,
            ..TaskResult::default()
        };
        self.tasks.record_result(task_id, incoming).await?;
        Ok(())
    }
}

#[async_trait]
impl RunPreparer for RunReportHooks {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        self.inner.prepare(run).await
    }

    async fn finished(&self, run: &Run) {
        self.inner.finished(run).await;
        if run.status.is_terminal()
            && let Err(e) = self.attach_report(run).await
        {
            tracing::warn!(run = %run.id, error = %e, "could not attach the run report to the task");
        }
    }
}
