//! The owner's choices about when an automation runs and what happens when
//! that goes wrong: missed times, retries, and "run after another one".

use super::AutomationService;
use crate::error::{AutomationError, AutomationResult};
use crate::ids::WorkflowId;
use crate::model::{RetryPolicy, StepKind, Trigger, Workflow, WorkflowSpec};
use crate::schedule::MissedRunPolicy;
use serde::{Deserialize, Serialize};

/// Most times an owner may have a failed step tried again.
pub const MAX_RETRIES: u32 = 5;
/// Shortest and longest first wait an owner may choose.
pub const MIN_RETRY_WAIT_SECS: u64 = 10;
pub const MAX_FIRST_RETRY_WAIT_SECS: u64 = 60 * 60;
/// Waits double, but never grow beyond this.
pub const MAX_RETRY_WAIT_SECS: u64 = 6 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOptions {
    /// What to do about times missed while the app was off. `None` for an
    /// automation without a schedule; `None` on saving changes nothing.
    #[serde(default)]
    pub missed: Option<MissedRunPolicy>,
    /// How often a failed step is tried again (0: never).
    pub retries: u32,
    /// Wait before the first retry; each further wait is twice as long.
    pub first_wait_secs: u64,
    /// Run after this automation succeeds, instead of on its own trigger.
    #[serde(default)]
    pub run_after: Option<WorkflowId>,
}

/// The retry policy in force: an action step's own, where one has it.
fn retry_of(spec: &WorkflowSpec) -> &RetryPolicy {
    spec.steps
        .iter()
        .find_map(|s| match &s.kind {
            StepKind::Action { retry, .. } => retry.as_ref(),
            _ => None,
        })
        .unwrap_or(&spec.retry)
}

impl RunOptions {
    pub fn of(spec: &WorkflowSpec, run_after: Option<WorkflowId>) -> Self {
        let retry = retry_of(spec);
        Self {
            missed: match &spec.trigger {
                Trigger::Schedule { schedule } => Some(schedule.missed),
                _ => None,
            },
            retries: retry.max_attempts.saturating_sub(1),
            first_wait_secs: retry.initial_delay_secs,
            run_after,
        }
    }

    fn check(&self) -> AutomationResult<()> {
        if self.retries > MAX_RETRIES {
            return Err(AutomationError::BadInput(format!(
                "a failed step can be tried again at most {MAX_RETRIES} times"
            )));
        }
        if !(MIN_RETRY_WAIT_SECS..=MAX_FIRST_RETRY_WAIT_SECS).contains(&self.first_wait_secs) {
            return Err(AutomationError::BadInput(format!(
                "the first wait must be between {MIN_RETRY_WAIT_SECS} seconds and {} minutes",
                MAX_FIRST_RETRY_WAIT_SECS / 60
            )));
        }
        Ok(())
    }

    /// Write the missed-run and retry choices into a definition. The choice
    /// is for the whole automation, so it replaces retry settings of single
    /// steps. Untouched retry choices leave the stored policy as it is.
    fn apply(&self, spec: &mut WorkflowSpec) {
        if let (Trigger::Schedule { schedule }, Some(missed)) = (&mut spec.trigger, self.missed) {
            schedule.missed = missed;
        }
        let now = Self::of(spec, None);
        if (now.retries, now.first_wait_secs) == (self.retries, self.first_wait_secs) {
            return;
        }
        for step in &mut spec.steps {
            if let StepKind::Action { retry, .. } = &mut step.kind {
                *retry = None;
            }
        }
        spec.retry = RetryPolicy {
            max_attempts: self.retries + 1,
            initial_delay_secs: self.first_wait_secs,
            multiplier: 2.0,
            max_delay_secs: MAX_RETRY_WAIT_SECS,
            ..RetryPolicy::default()
        };
    }
}

impl AutomationService {
    pub async fn run_options(&self, id: WorkflowId) -> AutomationResult<RunOptions> {
        let wf = self.get(id).await?;
        Ok(RunOptions::of(&wf.spec, self.run_after(id).await?))
    }

    /// Save all of an automation's run options. Runs already triggered keep
    /// the definition they started with.
    pub async fn set_run_options(
        &self,
        id: WorkflowId,
        options: &RunOptions,
    ) -> AutomationResult<Workflow> {
        let read = self.get(id).await?;
        let mut spec = read.spec.clone();
        // Unchanged waits are accepted whatever they are: a definition may
        // hold values this form does not offer.
        let current = RunOptions::of(&spec, None);
        if (current.retries, current.first_wait_secs) != (options.retries, options.first_wait_secs)
        {
            options.check()?;
        }
        options.apply(&mut spec);
        // Checked before the link is touched, so a refusal changes nothing.
        self.check_for_save(&spec, Some(id)).await?;
        self.set_run_after(id, options.run_after).await?;
        // Not `update`: that would undo a question or a switch-off saved meanwhile.
        self.update_from(read, spec).await
    }
}
