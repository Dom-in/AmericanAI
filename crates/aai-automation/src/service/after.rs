//! Starting an automation after another one succeeded ([`crate::after`]).
//!
//! Every scheduler pass looks for successful runs whose followers have not
//! reacted yet. That state is in the database, so a success just before a
//! crash, or while the emergency stop is engaged, is picked up later instead
//! of being lost, and the start itself is de-duplicated like an event, so it
//! never happens twice. A follower's run is unprompted: its own rate caps,
//! daily model-run caps, cost limit and pre-check all apply.

use super::AutomationService;
use super::hooks::StartedBy;
use super::scheduler::TickReport;
use super::trigger::{SkipReason, TriggerOutcome};
use crate::after::{self, LinkProblem};
use crate::error::{AutomationError, AutomationResult};
use crate::hooks::MAX_HOOK_CHAIN;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::store::WorkflowFilter;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

/// Topic recorded on runs started because another automation succeeded.
pub const STARTED_AFTER_AUTOMATION: &str = "automation.succeeded";

/// A success older than this no longer starts anything (the emergency stop
/// was engaged, or the app was off, for longer than that).
const MAX_SUCCESS_AGE_HOURS: i64 = 24;

impl AutomationService {
    /// The automation `id` runs after, if it follows one.
    pub async fn run_after(&self, id: WorkflowId) -> AutomationResult<Option<WorkflowId>> {
        self.inner.after.get(id).await
    }

    /// Every link, follower to followed.
    pub async fn run_after_links(&self) -> AutomationResult<HashMap<WorkflowId, WorkflowId>> {
        self.inner.after.all().await
    }

    /// Make `id` run after every success of `after` instead of on its own
    /// trigger, or (`None`) give it its own trigger back. Refused when the
    /// other automation is missing or belongs to another company, and when
    /// the link would close a circle or make a chain longer than
    /// [`MAX_HOOK_CHAIN`].
    pub async fn set_run_after(
        &self,
        id: WorkflowId,
        after: Option<WorkflowId>,
    ) -> AutomationResult<()> {
        let wf = self.get(id).await?;
        // Two links made at once must not close a circle between them.
        let _admission = self.inner.admission.lock().await;
        if self.run_after(id).await? == after {
            return Ok(());
        }
        if let Some(after) = after {
            let source = self.get(after).await?;
            if source.spec.company != wf.spec.company {
                return Err(AutomationError::BadInput(
                    "an automation can only run after one of the same company".into(),
                ));
            }
            let mut links = self.run_after_links().await?;
            links.remove(&id);
            let workflows = self
                .store()
                .list_workflows(&WorkflowFilter::default())
                .await?;
            let edges = after::edges(&workflows, &links);
            after::check_link(&edges, after, id).map_err(|problem| {
                AutomationError::BadInput(match problem {
                    LinkProblem::Circle => format!(
                        "\"{}\" cannot run after \"{}\": they would start each other in a circle",
                        wf.spec.name, source.spec.name
                    ),
                    LinkProblem::TooLong => {
                        format!("at most {MAX_HOOK_CHAIN} automations can run one after another")
                    }
                })
            })?;
        }
        self.inner.after.set(id, after, self.now()).await?;
        // Takes the schedule away, or restarts it from now.
        self.reschedule(&wf).await
    }

    /// Start the followers of every success they have not reacted to yet.
    pub(super) async fn fire_followers(
        &self,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> AutomationResult<()> {
        let oldest = now - Duration::hours(MAX_SUCCESS_AGE_HOURS);
        for (follower, source) in self.inner.after.pending(oldest).await? {
            if let Err(e) = self.fire_follower(follower, source, now, report).await {
                tracing::error!(workflow = %follower, run = %source, error = %e, "automation: follower could not be started");
                report
                    .errors
                    .push(format!("workflow {follower} after run {source}: {e}"));
            }
        }
        Ok(())
    }

    async fn fire_follower(
        &self,
        follower: WorkflowId,
        source: WorkflowRunId,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> AutomationResult<()> {
        let Some(run) = self.store().get_run(source).await? else {
            return Ok(());
        };
        let name = self
            .store()
            .get_version(run.workflow_id, run.workflow_version)
            .await?
            .map(|w| w.spec.name)
            .unwrap_or_default();
        let outcome = self
            .start_chained(
                follower,
                StartedBy {
                    workflow: run.workflow_id,
                    run: run.id,
                    trigger: &run.trigger,
                    key: format!("after:{}", run.id),
                    topic: STARTED_AFTER_AUTOMATION,
                    summary: format!("Automation \"{name}\" succeeded"),
                },
            )
            .await?;
        match outcome {
            TriggerOutcome::Started(run) => report.fired.push((follower, run.id)),
            // Engaged since this pass began: look again once it is released.
            TriggerOutcome::Skipped(SkipReason::EmergencyStop) => return Ok(()),
            // Started before a crash, but not yet marked below.
            TriggerOutcome::Skipped(SkipReason::Duplicate) => {}
            TriggerOutcome::Skipped(SkipReason::Held { detail }) => {
                report.held.push((follower, detail));
            }
            TriggerOutcome::Skipped(reason) => report.not_fired.push((follower, Some(reason))),
        }
        self.inner.after.mark_handled(follower, source, now).await
    }
}
