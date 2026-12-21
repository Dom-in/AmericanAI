//! Choosing an automation's pre-check, and reading what checks came to.

use super::AutomationService;
use crate::error::AutomationResult;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{StepRun, Workflow, WorkflowRun};
use crate::precheck::{CheckOutput, PRE_CHECK_STEP, PreCheck};
use serde_json::Value;

impl AutomationService {
    /// Set, change or (with `None`) remove an automation's pre-check.
    ///
    /// `baseline` is what the next check compares with, as the application
    /// just read it; without one the first check only records it. The
    /// definition and the baseline are saved together, so a check never
    /// compares one source with what another one looked like. Setting the
    /// check it already has keeps what it has seen, and lets a check that was
    /// waiting after a failure try again at its next time.
    pub async fn set_pre_check(
        &self,
        id: WorkflowId,
        check: Option<PreCheck>,
        baseline: Option<Value>,
    ) -> AutomationResult<Workflow> {
        let current = self.get(id).await?;
        if current.spec.pre_check == check {
            if check.is_some() {
                self.inner.gates.clear_backoff(id, self.now()).await?;
            }
            return Ok(current);
        }
        let mut spec = current.spec.clone();
        spec.pre_check = check;
        self.save_edit(current, spec, Some(baseline)).await
    }

    /// Give an automation that was just created with a pre-check something to
    /// compare its first check with.
    pub async fn set_check_baseline(&self, id: WorkflowId, cursor: &Value) -> AutomationResult<()> {
        self.inner
            .gates
            .set_baseline(id, Some(cursor), self.now())
            .await
    }

    /// The pre-check records of these runs; runs without one are left out.
    pub async fn pre_checks_of(&self, runs: &[WorkflowRunId]) -> AutomationResult<Vec<StepRun>> {
        self.store().steps_named(runs, PRE_CHECK_STEP).await
    }

    /// What a run's pre-check found, when it had one that passed.
    pub(super) async fn check_output(
        &self,
        run: &WorkflowRun,
    ) -> AutomationResult<Option<CheckOutput>> {
        let record = self.store().get_step(run.id, PRE_CHECK_STEP).await?;
        Ok(match record.and_then(|r| r.output) {
            Some(output) => Some(serde_json::from_value(output)?),
            None => None,
        })
    }
}
