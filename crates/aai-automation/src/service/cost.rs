//! Owners' per-run cost limits ([`crate::cost_check`]): reading, setting and
//! the hold the engine applies before a run's first model step.

use super::AutomationService;
use crate::cost_check::{self, MAX_LIMIT_USD, cost_already_approved, hold_prompt};
use crate::error::{AutomationError, AutomationResult};
use crate::ids::WorkflowId;
use crate::model::{TriggerKind, Workflow, WorkflowRun};

impl AutomationService {
    /// The automation's "ask me when one run would exceed" limit, in US dollars.
    pub async fn cost_limit(&self, workflow: WorkflowId) -> AutomationResult<Option<f64>> {
        self.inner.cost_checks.limit(workflow).await
    }

    /// Set (`Some`) or remove (`None`) the automation's per-run cost limit.
    pub async fn set_cost_limit(
        &self,
        workflow: WorkflowId,
        limit_usd: Option<f64>,
    ) -> AutomationResult<Option<f64>> {
        self.get(workflow).await?;
        let micros = match limit_usd {
            None => None,
            Some(usd) => Some(cost_check::limit_micros(usd).ok_or_else(|| {
                AutomationError::BadInput(format!(
                    "the limit must be more than $0 and at most ${MAX_LIMIT_USD:.0}"
                ))
            })?),
        };
        self.inner
            .cost_checks
            .set(workflow, micros, self.now())
            .await?;
        self.cost_limit(workflow).await
    }

    /// What one run of the automation is expected to cost at most, from the
    /// application's estimate. `Ok(None)`: no estimate yet.
    pub async fn per_run_cost_estimate(&self, workflow: WorkflowId) -> Result<Option<f64>, String> {
        self.inner.cost_estimate.per_run_high_usd(workflow).await
    }

    /// Why this run must wait for a person before a model step, if it must:
    /// it was not started by a person ("Run now" is the owner asking), the
    /// automation has a cost limit, no step of the run has an approved
    /// cost check yet, and the estimate is above the limit or unknown.
    /// Every automatic retry of a model step (`retrying`: the one about to
    /// start) is taken to cost as much as one more run.
    pub(crate) async fn cost_hold(
        &self,
        wf: &Workflow,
        run: &WorkflowRun,
        retrying: bool,
    ) -> AutomationResult<Option<String>> {
        if run.trigger.kind == TriggerKind::Manual {
            return Ok(None);
        }
        let Some(limit) = self.cost_limit(wf.id).await? else {
            return Ok(None);
        };
        if cost_already_approved(&self.store().steps_of(run.id).await?) {
            return Ok(None);
        }
        let tries = 1 + self.inner.gates.model_retries_of_run(run.id).await? + u32::from(retrying);
        let estimate = self
            .per_run_cost_estimate(wf.id)
            .await
            .map(|high| high.map(|usd| usd * f64::from(tries)));
        if let Err(e) = &estimate {
            tracing::warn!(workflow = %wf.id, error = %e, "automation: run cost could not be estimated");
        }
        Ok(hold_prompt(&wf.spec.name, limit, &estimate))
    }
}
