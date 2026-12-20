//! "Ask me first": the owner puts a question in front of an automation's
//! step, changes it, or takes it away.

use super::{automation_action, automation_resource};
use crate::AppCore;
use aai_automation::ask::{self, AskStep};
use aai_automation::{Workflow, WorkflowId};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use serde_json::json;

impl AppCore {
    /// Ask the owner before `step` runs (`Some`), or stop asking (`None`).
    /// Authorised and audited like switching the automation on or off, since
    /// taking a question away loosens it. Saved as a new version: runs that
    /// already started keep the steps they started with. Refused when the
    /// automation was changed or switched on or off while this was saving.
    pub async fn automation_ask_set(
        &self,
        actor: &Actor,
        id: WorkflowId,
        step: &str,
        question: Option<&AskStep>,
    ) -> CoreResult<Workflow> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        let mut spec = wf.spec.clone();
        match question {
            Some(q) => ask::set(&mut spec, step, q).map_err(CoreError::Invalid)?,
            None => {
                if !ask::remove(&mut spec, step) {
                    return Err(CoreError::Conflict(
                        "this automation does not ask before that step".into(),
                    ));
                }
            }
        }
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({
                    "automation": if question.is_some() { "ask_set" } else { "ask_remove" },
                    "workflow_id": id.to_string(),
                    "step": step,
                    "if_unanswered": question.map(|q| q.if_unanswered),
                }),
            )
            .await?;
        let outcome = self
            .automation
            .update_from(wf, spec)
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "ask_set", &outcome)
            .await;
        outcome
    }
}
