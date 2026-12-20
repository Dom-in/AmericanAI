//! The "When it runs" settings of an automation: missed times, retries, and
//! running after another automation succeeds. The engine holds the rules
//! (`aai_automation::RunOptions`); here a change is authorised and audited
//! like switching the automation on or off.

use super::{automation_action, automation_resource};
use crate::AppCore;
use aai_automation::{AutomationError, RunOptions, WorkflowId};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use serde::Serialize;
use serde_json::json;

/// Whether the followed automation can still start its follower.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    On,
    Off,
    /// Deleted since: the follower waits until the owner chooses again. It
    /// does not go back to its own schedule by itself.
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunAfterView {
    pub workflow_id: WorkflowId,
    /// `None` when it was deleted.
    pub name: Option<String>,
    pub state: SourceState,
}

impl AppCore {
    pub(super) async fn run_after_view(&self, source: WorkflowId) -> CoreResult<RunAfterView> {
        let (name, state) = match self.automation.get(source).await {
            Ok(wf) if wf.spec.enabled => (Some(wf.spec.name), SourceState::On),
            Ok(wf) => (Some(wf.spec.name), SourceState::Off),
            Err(AutomationError::NotFound { .. }) => (None, SourceState::Deleted),
            Err(e) => return Err(e.into()),
        };
        Ok(RunAfterView {
            workflow_id: source,
            name,
            state,
        })
    }

    /// Save when an automation runs, what happens to missed times and how
    /// often a failed step is tried again.
    pub async fn automation_run_options_set(
        &self,
        actor: &Actor,
        id: WorkflowId,
        options: &RunOptions,
    ) -> CoreResult<RunOptions> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "run_options", "workflow_id": id.to_string(), "options": options }),
            )
            .await?;
        let outcome = self
            .automation
            .set_run_options(id, options)
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "run_options", &outcome)
            .await;
        outcome?;
        Ok(self.automation.run_options(id).await?)
    }
}
