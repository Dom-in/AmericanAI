//! The outgoing secret check in the gatekeeper (see [`crate::outgoing`]).
//!
//! Asked after the policy did not deny a call, and before the
//! destructive-command guard, the network allowlist and grants: no grant and
//! no policy can let a secret out unseen. The held call is critical risk, so
//! it is decided at the desk, once, by a person with the authority for it.

use super::attempt::{Attempt, panic_message};
use super::exec::Held;
use super::{ToolRegistry, Vetted, grant_gate, net_gate};
use crate::approval::{ApprovalRequest, args_digest};
use crate::audit::AuditDecision;
use crate::context::ToolContext;
use crate::error::ToolError;
use crate::outgoing::{
    CHECK_INCOMPLETE, Found, Outgoing, OutgoingHold, SECRET_KINDS, Seen, check, restore,
};
use crate::output::ToolResult;
use aai_core::{Event, EventKind, RiskLevel};
use aai_security::KnownSecrets;
use serde_json::{Value, json};
use std::sync::Arc;

impl ToolRegistry {
    /// What a vetted call would send that it must not send unseen.
    /// `Ok(None)`: nothing found, or the call stays on this computer.
    pub(super) async fn check_outgoing(
        &self,
        ctx: &ToolContext,
        vetted: &Vetted,
        args: &Value,
    ) -> Result<Option<Found>, ToolError> {
        let tool = &vetted.tool;
        if !tool.sends_out(args) {
            return Ok(None);
        }
        // Third-party code as far as the gatekeeper is concerned: a panic in
        // it refuses the call.
        let asked = (Arc::clone(tool), ctx.clone(), args.clone());
        let mut out: Outgoing =
            tokio::spawn(async move { asked.0.outgoing(&asked.1, &asked.2).await })
                .await
                .map_err(check_failed)??;
        let known = match self.approvals.vault().known().await {
            Ok(known) => known,
            Err(e) => {
                // Without the stored credentials the answer would be a guess.
                tracing::error!(error = %e, "the stored credentials could not be read; outgoing calls are held");
                out.incomplete = true;
                Arc::new(KnownSecrets::default())
            }
        };
        let args = args.clone();
        tokio::task::spawn_blocking(move || check(&args, out, &known))
            .await
            .map_err(check_failed)
    }

    /// Hold a call that would send a secret, or refuse it when nobody can
    /// answer.
    pub(super) async fn hold_secret(
        &self,
        attempt: Attempt<'_>,
        vetted: Vetted,
        found: Found,
        args: Value,
    ) -> ToolResult {
        let masked = found.masked.clone();
        let mut result = self.hold_or_refuse(attempt, vetted, found, args).await;
        result.masked_arguments = Some(masked);
        result
    }

    async fn hold_or_refuse(
        &self,
        mut attempt: Attempt<'_>,
        mut vetted: Vetted,
        found: Found,
        args: Value,
    ) -> ToolResult {
        let ctx = attempt.ctx;
        let risk = RiskLevel::Critical;
        let refused = grant_gate::hard_refused(ctx, &vetted, risk, &args);
        // The same card says what else is unusual about the call.
        let mut notes = vec![found.hold.sentence()];
        notes.extend(vetted.destructive.as_ref().map(|d| d.card_text()));
        notes.extend(net_gate::undeclared(ctx, &vetted, &args).map(|e| e.to_string()));
        let note = found.hide_in(&notes.join("\n"));

        // From here on the call is described without the secret.
        vetted.assessment.summary = format!(
            "{}. {}",
            found.hold.sentence(),
            found.hide_in(&vetted.assessment.summary)
        );
        vetted.assessment.risk = risk;
        attempt.assessment = Some(vetted.assessment.clone());

        if let Some(error) = refused {
            let error = ToolError::PolicyDenied(found.hide_in(&error.to_string()));
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        if !net_gate::person_can_answer(ctx) {
            self.publish_secret_refusal(ctx, &attempt.tool_name, &found.hold);
            let error = ToolError::PolicyDenied(format!(
                "{}. Nobody is available to allow it, so nothing was sent. Leave the secret out: \
                 tools that need a credential take it from the app's secure store by themselves",
                found.hold.sentence()
            ));
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        let descriptor = vetted.tool.descriptor().clone();
        let held = Held {
            descriptor: &descriptor,
            assessment: &vetted.assessment,
            risk,
            note: Some(note),
            destructive: vetted.destructive.is_some(),
            outgoing: Some(found),
        };
        self.hold_for_approval(attempt, held, args).await
    }

    fn publish_secret_refusal(&self, ctx: &ToolContext, tool: &str, hold: &OutgoingHold) {
        let Some(bus) = &self.events else { return };
        bus.publish(Event::new(
            EventKind::AgentBlocked,
            hold.sentence(),
            json!({
                "message": format!("{}. It was not sent.", hold.sentence()),
                "tool": tool,
                SECRET_KINDS: hold.kinds,
                "destination": hold.destination,
                "run_id": ctx.run_id,
                "employee_id": ctx.employee_id,
                "task_id": ctx.task_id,
                "company_id": ctx.company_id,
            }),
        ));
    }

    /// The exact arguments of an approved request, and what the person was
    /// told about its secrets.
    pub(super) async fn unseal(
        &self,
        request: &ApprovalRequest,
    ) -> Result<(Value, Option<Seen>), ToolError> {
        if request.outgoing.is_none() {
            return Ok((request.arguments.clone(), None));
        }
        let gone = |why: String| {
            ToolError::ApprovalState(format!(
                "the held text of this request is no longer available ({why}); nothing was sent. \
                 The employee has to try again"
            ))
        };
        let sealed = self.approvals.vault().open(request.id).await;
        let sealed = sealed
            .map_err(gone)?
            .ok_or_else(|| gone("it was not kept".into()))?;
        let (args, seen) = restore(&request.arguments, &sealed).map_err(gone)?;
        if args_digest(&args) != request.args_digest {
            return Err(gone("it does not match what was held".into()));
        }
        Ok((args, Some(seen)))
    }

    /// Just before an approved call runs: it may send only the secrets the
    /// person was told about. Files can change while a request waits. Returns
    /// those secrets.
    pub(super) async fn recheck_outgoing(
        &self,
        ctx: &ToolContext,
        vetted: &Vetted,
        args: &Value,
        seen: Option<&Seen>,
    ) -> Result<Option<Found>, ToolError> {
        match (self.check_outgoing(ctx, vetted, args).await?, seen) {
            (None, None) => Ok(None),
            (None, Some(_)) => Err(ToolError::PolicyDenied(
                "what this would send has changed since it was held, so nothing was sent".into(),
            )),
            (Some(f), Some(seen)) if f.same_as(seen) => Ok(Some(f)),
            // Also when only something harmless was added: nobody saw it.
            (Some(f), Some(_)) => Err(ToolError::PolicyDenied(format!(
                "{}. What it would send has changed since it was approved, so nothing was sent",
                f.hold.sentence()
            ))),
            (Some(f), None) => Err(ToolError::PolicyDenied(format!(
                "{}. That was not part of what was approved, so nothing was sent",
                f.hold.sentence()
            ))),
        }
    }
}

fn check_failed(e: tokio::task::JoinError) -> ToolError {
    let why = if e.is_panic() {
        panic_message(e.into_panic().as_ref())
    } else {
        "it was cancelled".into()
    };
    ToolError::PolicyDenied(format!(
        "the check for secrets in outgoing data failed ({why}); nothing was sent"
    ))
}

/// For the model: why it was held and what to do instead.
pub(super) fn advice(hold: &OutgoingHold) -> &'static str {
    if hold.kinds.iter().all(|k| k == CHECK_INCOMPLETE) {
        return " It was held because not everything it sends could be checked for secrets.";
    }
    " It was held because it contains what looks like a secret. Only the owner or an admin can let it out; do \
     not send it another way, in pieces or encoded. Tools that need a credential take it from the \
     app's secure store by themselves."
}
