//! The gatekeeper's steps: vetting a call, refusing, holding and running it.

use super::attempt::{Attempt, cap_data, panic_message, printable, validate_against};
use super::{ToolRegistry, Vetted, leave_gate};
use crate::approval::{ApprovalId, ApprovalRequest, ApprovalStatus};
use crate::audit::{AuditDecision, AuditOutcome};
use crate::context::ToolContext;
use crate::descriptor::ToolDescriptor;
use crate::error::ToolError;
use crate::outgoing::{Found, SECRET_KINDS};
use crate::output::{ToolFailure, ToolOutput, ToolResult, ToolStatus, truncate_with_marker};
use crate::tool::{CallAssessment, Tool};
use aai_core::{Event, EventKind, RiskLevel};
use serde_json::{Value, json};
use std::sync::Arc;

/// In the `AgentBlocked` event and the result of a held call: whether the
/// destructive-command guard held it. The text on the card is for people;
/// this is what code looks at.
pub const HELD_BY_GUARD: &str = "held_by_guard";

/// A call to hold for a person's decision.
pub(super) struct Held<'d> {
    pub descriptor: &'d ToolDescriptor,
    pub assessment: &'d CallAssessment,
    pub risk: RiskLevel,
    /// Why no grant covered it (from the grant check), for the approval card.
    pub note: Option<String>,
    /// Held by the destructive-command guard, whatever the policy says.
    pub destructive: bool,
    /// Held by the outgoing secret check; its masked arguments are stored.
    pub outgoing: Option<Found>,
}

impl ToolRegistry {
    /// Existence, permission, schema and assessment checks, shared by both entry points.
    pub(super) fn vet(
        &self,
        ctx: &ToolContext,
        name: &str,
        args: &Value,
        attempt: &mut Attempt<'_>,
    ) -> Result<Vetted, (AuditDecision, ToolError)> {
        let tool = self.get(name).cloned().ok_or_else(|| {
            (
                AuditDecision::UnknownTool,
                ToolError::UnknownTool(printable(name)),
            )
        })?;
        let d = tool.descriptor();
        attempt.tool_name = d.id.clone();
        attempt.descriptor = Some(d.clone());

        if !ctx.permissions.has(&d.permission) {
            return Err((
                AuditDecision::DeniedPermission,
                ToolError::PermissionDenied {
                    tool: d.id.clone(),
                    permission: d.permission.clone(),
                },
            ));
        }

        validate_against(d, args).map_err(|e| (AuditDecision::InvalidArguments, e))?;

        // A tool's assessment is third-party code as far as the gatekeeper is
        // concerned: a panic in it must refuse the call, not take the caller down.
        let assessed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tool.assess(ctx, args).map(|a| {
                (
                    a,
                    tool.requires_approval(ctx, args),
                    tool.destructive(ctx, args),
                )
            })
        }))
        .map_err(|p| {
            (
                AuditDecision::DeniedPolicy,
                ToolError::Panicked(panic_message(p.as_ref())),
            )
        })?;
        let (mut assessment, requires_approval, destructive) = assessed.map_err(|e| {
            let decision = match &e {
                ToolError::InvalidArguments(_) => AuditDecision::InvalidArguments,
                ToolError::PermissionDenied { .. } | ToolError::SensitivePath { .. } => {
                    AuditDecision::DeniedPermission
                }
                _ => AuditDecision::DeniedPolicy,
            };
            (decision, e)
        })?;
        if let Some(d) = &destructive {
            assessment.risk = assessment.risk.max(RiskLevel::High);
            assessment.summary = format!(
                "DESTRUCTIVE: {}. {}",
                d.summary.join("; "),
                assessment.summary
            );
        }
        attempt.assessment = Some(assessment.clone());

        for permission in &assessment.extra_permissions {
            if !ctx.permissions.has(permission) {
                return Err((
                    AuditDecision::DeniedPermission,
                    ToolError::PermissionDenied {
                        tool: d.id.clone(),
                        permission: permission.clone(),
                    },
                ));
            }
        }
        Ok(Vetted {
            tool,
            assessment,
            requires_approval,
            destructive,
        })
    }

    /// Audit and return a refusal. Nothing has run.
    pub(super) async fn refuse(
        &self,
        attempt: Attempt<'_>,
        decision: AuditDecision,
        error: ToolError,
    ) -> ToolResult {
        let failure = ToolFailure::from(&error);
        let mut record = attempt.record(decision, AuditOutcome::NotRun);
        record.error_code = Some(failure.code.clone());
        record.error = Some(failure.message.clone());
        if let Err(e) = self.audit.insert(&record).await {
            // The call is refused either way; the missing row is reported loudly.
            tracing::error!(tool = %attempt.tool_name, error = %e, "failed to write tool audit record for a refused call");
        }
        tracing::warn!(tool = %attempt.tool_name, employee = %attempt.ctx.employee_id, code = %failure.code, "tool call refused");
        attempt.result(ToolStatus::Denied, String::new(), Some(failure))
    }

    pub(super) async fn hold_for_approval(
        &self,
        mut attempt: Attempt<'_>,
        held: Held<'_>,
        args: Value,
    ) -> ToolResult {
        let Held {
            descriptor,
            assessment,
            risk,
            note,
            destructive,
            outgoing,
        } = held;
        let ctx = attempt.ctx;
        if ctx.refuse_instead_of_holding {
            let error = ToolError::NeedsApproval(assessment.summary.clone());
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        let existing = match self
            .approvals
            .find_pending(ctx.run_id, &descriptor.id, &attempt.digest)
            .await
        {
            Ok(found) => found,
            Err(e) => {
                return self
                    .refuse(attempt, AuditDecision::ApprovalRequired, e)
                    .await;
            }
        };
        let (request, created) = match existing {
            Some(r) => (r, false),
            None => {
                let id = ApprovalId::new();
                let (arguments, hold) = match outgoing {
                    None => (args, None),
                    Some(found) => {
                        // Sealed first: a request that could not be sent as it
                        // was held must not be offered.
                        let sealed = match found.sealed() {
                            Ok(text) => self.approvals.vault().seal(id, &text).await,
                            Err(e) => Err(e.to_string()),
                        };
                        if let Err(e) = sealed {
                            let error = ToolError::PolicyDenied(format!(
                                "{}. It could not be kept for a decision ({e}), so nothing was sent",
                                found.hold.sentence()
                            ));
                            return self
                                .refuse(attempt, AuditDecision::ApprovalRequired, error)
                                .await;
                        }
                        (found.masked, Some(found.hold))
                    }
                };
                let request = ApprovalRequest {
                    id,
                    tool: descriptor.id.clone(),
                    tool_version: descriptor.version.clone(),
                    arguments,
                    args_digest: attempt.digest.clone(),
                    summary: assessment.summary.clone(),
                    risk,
                    effect: descriptor.effect,
                    run_id: ctx.run_id,
                    employee_id: ctx.employee_id,
                    task_id: ctx.task_id,
                    company_id: ctx.company_id,
                    workspace_root: ctx.workspace.root().to_string_lossy().into_owned(),
                    status: ApprovalStatus::Pending,
                    decided_by: None,
                    decision_note: None,
                    outcome: None,
                    created_at: aai_core::now(),
                    decided_at: None,
                    executed_at: None,
                    outgoing: hold,
                };
                if let Err(e) = self.approvals.insert(&request).await {
                    self.approvals.discard_hidden(&request).await;
                    return self
                        .refuse(attempt, AuditDecision::ApprovalRequired, e)
                        .await;
                }
                (request, true)
            }
        };
        attempt.approval_id = Some(request.id);

        let record = attempt.record(
            AuditDecision::ApprovalRequired,
            AuditOutcome::PendingApproval,
        );
        if let Err(e) = self.audit.insert(&record).await {
            tracing::error!(tool = %attempt.tool_name, error = %e, "failed to write tool audit record for a held call");
        }
        if created && let Some(bus) = &self.events {
            bus.publish(Event::new(
                EventKind::AgentBlocked,
                format!("Approval needed: {}", request.summary),
                json!({
                    "reason": "tool_approval_required",
                    "approval_id": request.id,
                    "tool": request.tool,
                    "risk": request.risk,
                    "run_id": ctx.run_id,
                    "employee_id": ctx.employee_id,
                    "task_id": ctx.task_id,
                    "company_id": ctx.company_id,
                    "grant_note": note,
                    HELD_BY_GUARD: destructive,
                    SECRET_KINDS: request.outgoing.as_ref().map(|o| &o.kinds),
                }),
            ));
        }

        let content = format!(
            "APPROVAL PENDING: this {risk:?}-risk action ({summary}) needs human approval before it can run. Nothing has been executed. \
             Approval request id: {id}. Do not retry the call or attempt the action another way; continue with other work or wait for the decision.{advice}",
            summary = request.summary,
            id = request.id,
            advice = request.outgoing.as_ref().map_or("", leave_gate::advice),
        );
        let mut result = attempt.result(ToolStatus::ApprovalPending, content, None);
        result.data = json!({
            "approval_id": request.id,
            "risk": risk,
            "summary": request.summary,
            "grant_note": note,
            HELD_BY_GUARD: destructive,
        });
        result
    }

    /// Run a vetted, permitted call with timeout, cancellation and panic isolation.
    pub(super) async fn run(
        &self,
        attempt: Attempt<'_>,
        tool: Arc<dyn Tool>,
        args: Value,
        decision: AuditDecision,
    ) -> ToolResult {
        let ctx = attempt.ctx;
        let descriptor = tool.descriptor().clone();
        let mut record = attempt.record(decision, AuditOutcome::Started);

        // Fail closed: an action that cannot be audited does not run.
        if let Err(e) = self.audit.insert(&record).await {
            tracing::error!(tool = %descriptor.id, error = %e, "tool audit log unavailable; refusing to run");
            return attempt.result(
                ToolStatus::Error,
                String::new(),
                Some(ToolFailure::from(&e)),
            );
        }

        let watched = match &self.watch {
            // A watch keeps records of its own: like the audit trail, they
            // never hold a secret a person let this call send.
            Some(w) => match &attempt.secrets {
                Some(secrets) => {
                    let mut shown = args.clone();
                    secrets.cut_from_value(&mut shown);
                    w.begin(ctx, &descriptor.id, &shown).await
                }
                None => w.begin(ctx, &descriptor.id, &args).await,
            },
            None => None,
        };

        let limit = ctx
            .timeout
            .map_or(descriptor.timeout, |t| t.min(descriptor.timeout));
        let task_ctx = ctx.clone();
        let task_tool = Arc::clone(&tool);
        // A separate task isolates panics and lets a timed-out tool be dropped,
        // which is what releases (and thereby kills) any process tree it owns.
        let mut handle = tokio::spawn(async move { task_tool.execute(&task_ctx, args).await });

        let mut outcome: Result<ToolOutput, ToolError> = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => Err(ToolError::Cancelled),
            joined = tokio::time::timeout(limit, &mut handle) => match joined {
                Err(_) => Err(ToolError::Timeout(limit)),
                Ok(Err(join_error)) if join_error.is_panic() => Err(ToolError::Panicked(panic_message(join_error.into_panic().as_ref()))),
                Ok(Err(_)) => Err(ToolError::Cancelled),
                Ok(Ok(result)) => result,
            },
        };
        if matches!(outcome, Err(ToolError::Timeout(_) | ToolError::Cancelled)) {
            handle.abort();
            // Wait until the task has really been torn down so its resources are
            // released before we report. The join result is the expected
            // cancellation error (or a late completion we deliberately discard).
            let _ = (&mut handle).await;
        }

        if let Some(secrets) = &attempt.secrets {
            // An answer often repeats the question.
            match &mut outcome {
                Ok(output) => {
                    output.content = secrets.cut_from(&output.content);
                    secrets.cut_from_value(&mut output.data);
                }
                Err(ToolError::ProcessTimeout { partial_output, .. }) => {
                    *partial_output = secrets.cut_from(partial_output);
                }
                Err(_) => {}
            }
        }
        if let Some(w) = watched {
            // How the call ended stays; what was said about it is cut.
            let hidden = match &outcome {
                Err(ToolError::Timeout(_) | ToolError::ProcessTimeout { .. })
                | Err(ToolError::Cancelled)
                | Ok(_) => None,
                Err(e) => attempt
                    .secrets
                    .is_some()
                    .then(|| Err(ToolError::Execution(attempt.hide(&e.to_string())))),
            };
            w.end(hidden.as_ref().unwrap_or(&outcome)).await;
        }

        let result = match outcome {
            Ok(mut output) => {
                let cut =
                    truncate_with_marker(&mut output.content, descriptor.limits.max_output_bytes);
                let data = cap_data(output.data, descriptor.limits.max_output_bytes);
                record.outcome = AuditOutcome::Success;
                record.files_modified = output.files_modified.clone();
                record.output_bytes = output.content.len() as u64;
                record.truncated = output.truncated || cut;
                let mut result = attempt.result(ToolStatus::Success, output.content, None);
                result.data = data;
                result.files_modified = output.files_modified;
                result.untrusted = output.untrusted;
                result.truncated = record.truncated;
                result
            }
            Err(error) => {
                record.outcome = match &error {
                    ToolError::Timeout(_) | ToolError::ProcessTimeout { .. } => {
                        AuditOutcome::Timeout
                    }
                    ToolError::Cancelled => AuditOutcome::Cancelled,
                    _ => AuditOutcome::Error,
                };
                let mut failure = ToolFailure::from(&error);
                // Neither the audit trail nor an event may repeat what the
                // call sent.
                failure.message = attempt.hide(&failure.message);
                record.error_code = Some(failure.code.clone());
                record.error = Some(failure.message.clone());
                attempt.result(ToolStatus::Error, String::new(), Some(failure))
            }
        };

        self.notice_orders(ctx, &record.summary, &result);
        record.duration_ms = result.duration_ms;
        if let Err(e) = self.audit.finish(&record).await {
            // The row stays `started`, which itself marks the record as incomplete.
            tracing::error!(tool = %descriptor.id, invocation = %attempt.id, error = %e, "failed to finalise tool audit record");
        }
        result
    }
}
