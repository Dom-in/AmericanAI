//! Standing and run grants in the gatekeeper (see `aai-security/src/grants/WIRING.md`).
//!
//! The grant check is asked only after the call is vetted and only when the
//! approval policy does not deny it outright: a grant can loosen a "hold for
//! approval" into a run, never a policy denial or an emergency stop. A hard
//! refusal wins over everything, including `AllowWithinLimits`.

use super::judge::Purpose;
use super::{ToolRegistry, Vetted};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::grants::{CallStanding, GrantAction, GrantAnswer, GrantCall, GrantRefusal};
use aai_core::{ApprovalDecision, ApprovalPolicy, RiskLevel};
use serde_json::Value;

/// What the gatekeeper does after asking about grants.
pub(super) enum GrantStep {
    /// A grant covers the call: run it and record the grant.
    Run { grant_id: String },
    /// Never run it.
    Refuse(ToolError),
    /// No grant applies: the approval policy decides. Carries the grant
    /// check's reason, shown on the approval card.
    Policy { note: Option<String> },
    /// Hold for a person whatever the approval policy allows.
    Hold { note: String },
}

/// The question for the grant check, built from the vetted call and the
/// context only: never from model text.
pub(super) fn grant_call(
    ctx: &ToolContext,
    descriptor: &ToolDescriptor,
    summary: &str,
    risk: RiskLevel,
    args: &Value,
) -> GrantCall {
    GrantCall {
        company: ctx.company_id,
        employee: ctx.employee_id,
        run: ctx.run_id,
        tool: descriptor.id.clone(),
        action: GrantAction::for_tool(descriptor),
        goes_online: descriptor.environment == ExecEnvironment::Network,
        risk,
        arguments: args.clone(),
        working_folder: ctx.workspace.root().to_string_lossy().into_owned(),
        summary: summary.to_string(),
        delegated_by: ctx.delegated_by.clone(),
        attendance: ctx.attendance,
        standing: None,
    }
}

/// `decision` is the approval policy's, after the tool's own demand for a
/// person and the destructive-command guard.
fn standing(
    ctx: &ToolContext,
    descriptor: &ToolDescriptor,
    decision: ApprovalDecision,
) -> CallStanding {
    CallStanding {
        policy_allows: decision == ApprovalDecision::Allow,
        always_ask: ctx.approval_policy == ApprovalPolicy::AlwaysAsk,
        reads_workspace: descriptor.effect == Effect::Read
            && descriptor.environment == ExecEnvironment::Workspace,
        reads_sensitive: ctx.permissions.has(perm::FS_SENSITIVE),
        origin_known: ctx.origin_known,
    }
}

impl ToolRegistry {
    /// Ask the context's grant check (if any) about a vetted call the policy
    /// did not deny. `decision` is the policy's answer without grants.
    pub(super) async fn consult_grants(
        &self,
        ctx: &ToolContext,
        vetted: &Vetted,
        risk: RiskLevel,
        args: &Value,
        decision: ApprovalDecision,
        purpose: Purpose,
    ) -> GrantStep {
        let Some(grants) = &ctx.grants else {
            return GrantStep::Policy { note: None };
        };
        let descriptor = vetted.tool.descriptor();
        let mut call = grant_call(ctx, descriptor, &vetted.assessment.summary, risk, args);
        call.standing = Some(standing(ctx, descriptor, decision));
        let answer = match purpose {
            Purpose::Act => grants.check(&call).await,
            Purpose::Look => grants.look(&call).await,
        };
        match answer {
            // Critical risk and deletions are one-time-only: a grant never
            // covers them, whatever the grant check says.
            Ok(GrantAnswer::Allowed { grant_id })
                if risk == RiskLevel::Critical || call.action == GrantAction::Delete =>
            {
                tracing::warn!(tool = %descriptor.id, grant = %grant_id, "ignoring a grant for a one-time-only call");
                GrantStep::Policy {
                    note: Some(
                        "critical and destructive actions always need a one-time approval".into(),
                    ),
                }
            }
            Ok(GrantAnswer::Allowed { grant_id }) => GrantStep::Run { grant_id },
            Ok(GrantAnswer::NeedsHuman { reason }) => GrantStep::Policy { note: Some(reason) },
            Ok(GrantAnswer::MustAsk { reason }) => GrantStep::Hold { note: reason },
            Ok(GrantAnswer::Refused { kind, reason }) => {
                GrantStep::Refuse(ToolError::PolicyDenied(refusal_text(kind, &reason)))
            }
            Err(e) => {
                tracing::error!(tool = %descriptor.id, error = %e, "grant check failed; treating the call as not granted");
                match decision {
                    // Hold for a person, exactly as without grants.
                    ApprovalDecision::RequireApproval => GrantStep::Policy {
                        note: Some(format!("the grant check failed: {e}")),
                    },
                    // Never run on a failed check.
                    _ => GrantStep::Refuse(ToolError::PolicyDenied(format!(
                        "the grant check failed ({e}); the action was not run"
                    ))),
                }
            }
        }
    }
}

/// Second line for a person-approved call: the hard-refused list still applies.
pub(super) fn hard_refused(
    ctx: &ToolContext,
    vetted: &Vetted,
    risk: RiskLevel,
    args: &Value,
) -> Option<ToolError> {
    let grants = ctx.grants.as_ref()?;
    let call = grant_call(
        ctx,
        vetted.tool.descriptor(),
        &vetted.assessment.summary,
        risk,
        args,
    );
    grants
        .hard_refusal(&call)
        .map(|reason| ToolError::PolicyDenied(refusal_text(GrantRefusal::HardRefused, &reason)))
}

fn refusal_text(kind: GrantRefusal, reason: &str) -> String {
    match kind {
        GrantRefusal::HardRefused => {
            format!("this action is never allowed, with or without approval: {reason}")
        }
        GrantRefusal::NoApproverAvailable => format!(
            "Denied: this action needs a person's approval and nobody is available to approve it: {reason}"
        ),
        GrantRefusal::InvalidRequest => format!("the grant request was invalid: {reason}"),
    }
}
