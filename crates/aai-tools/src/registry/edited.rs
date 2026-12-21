//! Checking a held call again after a person changed its outgoing text.

use super::attempt::Attempt;
use super::{ToolRegistry, grant_gate};
use crate::approval::{ApprovalRequest, EditedCall};
use crate::audit::AuditDecision;
use crate::context::ToolContext;
use crate::draft::apply_draft;
use crate::error::ToolError;
use crate::output::ToolResult;
use aai_core::ApprovalDecision;
use std::collections::BTreeMap;

impl ToolRegistry {
    /// Put `texts` into the held call and check the result like a new call:
    /// the employee's permission now, the arguments against the schema, the
    /// tool's own assessment, the company's policy, the emergency stop and
    /// the hard-refused list. Runs nothing and changes nothing; a refusal is
    /// audited and returned. [`ToolRegistry::invoke_approved`] repeats the
    /// checks when the approved call runs.
    pub async fn recheck_edited(
        &self,
        ctx: &ToolContext,
        request: &ApprovalRequest,
        texts: &BTreeMap<String, String>,
    ) -> Result<EditedCall, Box<ToolResult>> {
        if request.outgoing.is_some() {
            // Its text is stored without the secret: nothing whole to edit.
            let mut attempt = Attempt::new(ctx, &request.tool, &request.arguments);
            attempt.approval_id = Some(request.id);
            let error = ToolError::InvalidArguments(
                "a request held because of a secret cannot be edited; send it once as it is, or deny it"
                    .into(),
            );
            return Err(Box::new(
                self.refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await,
            ));
        }
        let applied = match self.get(&request.tool) {
            Some(tool) => apply_draft(tool.as_ref(), &request.arguments, texts)
                .map_err(|e| (AuditDecision::InvalidArguments, e)),
            None => Err((
                AuditDecision::UnknownTool,
                ToolError::UnknownTool(request.tool.clone()),
            )),
        };
        let (args, fields) = match applied {
            Ok(applied) => applied,
            Err((decision, error)) => {
                let mut attempt = Attempt::new(ctx, &request.tool, &request.arguments);
                attempt.approval_id = Some(request.id);
                return Err(Box::new(self.refuse(attempt, decision, error).await));
            }
        };
        let mut attempt = Attempt::new(ctx, &request.tool, &args);
        attempt.approval_id = Some(request.id);
        let vetted = match self.vet(ctx, &request.tool, &args, &mut attempt) {
            Ok(v) => v,
            Err((decision, error)) => {
                return Err(Box::new(self.refuse(attempt, decision, error).await));
            }
        };
        let risk = vetted
            .assessment
            .risk
            .max(vetted.tool.descriptor().risk)
            .max(request.risk);
        let stopped = ctx.emergency_stopped();
        let refused = if matches!(
            ctx.approval_policy.decide(risk, stopped),
            ApprovalDecision::Deny
        ) {
            Some(ToolError::PolicyDenied(if stopped {
                "emergency stop is engaged; nothing was sent".into()
            } else {
                format!("the approval policy does not permit {risk:?}-risk actions")
            }))
        } else {
            grant_gate::hard_refused(ctx, &vetted, risk, &args)
        };
        if let Some(error) = refused {
            return Err(Box::new(
                self.refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await,
            ));
        }
        if let Err(error) = self.recheck_outgoing(ctx, &vetted, &args, None).await {
            return Err(Box::new(
                self.refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await,
            ));
        }
        Ok(EditedCall {
            arguments: args,
            fields,
            summary: vetted.assessment.summary,
            risk,
        })
    }
}
