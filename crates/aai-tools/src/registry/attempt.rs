//! Per-invocation bookkeeping and small helpers shared by the gatekeeper.

use crate::approval::{ApprovalId, ApprovalRequest, ApprovalStatus, args_digest};
use crate::audit::{AuditDecision, AuditOutcome, AuditRecord};
use crate::context::ToolContext;
use crate::descriptor::ToolDescriptor;
use crate::error::ToolError;
use crate::outgoing::Found;
use crate::output::{InvocationId, ToolFailure, ToolResult, ToolStatus};
use crate::schema;
use crate::tool::CallAssessment;
use serde_json::{Value, json};
use std::time::Instant;

/// Bookkeeping shared by every exit path of one invocation.
pub(super) struct Attempt<'a> {
    pub id: InvocationId,
    pub started: Instant,
    pub ctx: &'a ToolContext,
    pub tool_name: String,
    pub digest: String,
    pub descriptor: Option<ToolDescriptor>,
    pub assessment: Option<CallAssessment>,
    pub approval_id: Option<ApprovalId>,
    /// The grant that let the call run without a person, if any.
    pub grant_id: Option<String>,
    /// The secrets a person allowed this call to send: kept out of what is
    /// written about it.
    pub secrets: Option<Found>,
}

impl<'a> Attempt<'a> {
    pub(super) fn new(ctx: &'a ToolContext, tool: &str, args: &Value) -> Self {
        Self {
            id: InvocationId::new(),
            started: Instant::now(),
            ctx,
            tool_name: printable(tool),
            digest: args_digest(args),
            descriptor: None,
            assessment: None,
            approval_id: None,
            grant_id: None,
            secrets: None,
        }
    }

    /// `text` without the secrets of this call.
    pub(super) fn hide(&self, text: &str) -> String {
        match &self.secrets {
            Some(found) => found.hide_in(text),
            None => text.to_string(),
        }
    }

    pub(super) fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) fn record(&self, decision: AuditDecision, outcome: AuditOutcome) -> AuditRecord {
        let d = self.descriptor.as_ref();
        AuditRecord {
            id: self.id,
            at: aai_core::now(),
            run_id: self.ctx.run_id,
            employee_id: self.ctx.employee_id,
            task_id: self.ctx.task_id,
            company_id: self.ctx.company_id,
            tool: self.tool_name.clone(),
            tool_version: d.map(|d| d.version.clone()),
            args_digest: self.digest.clone(),
            summary: self
                .assessment
                .as_ref()
                .map(|a| printable(&a.summary))
                .unwrap_or_else(|| self.tool_name.clone()),
            risk: d.map(|d| {
                self.assessment
                    .as_ref()
                    .map_or(d.risk, |a| a.risk.max(d.risk))
            }),
            effect: d.map(|d| d.effect),
            decision,
            outcome,
            error_code: None,
            error: None,
            approval_id: self.approval_id,
            grant_id: self.grant_id.clone(),
            files_modified: Vec::new(),
            output_bytes: 0,
            truncated: false,
            duration_ms: self.elapsed_ms(),
        }
    }

    pub(super) fn result(
        &self,
        status: ToolStatus,
        content: String,
        error: Option<ToolFailure>,
    ) -> ToolResult {
        ToolResult {
            invocation_id: self.id,
            tool: self.tool_name.clone(),
            status,
            content,
            data: Value::Null,
            files_modified: Vec::new(),
            untrusted: false,
            truncated: false,
            error,
            approval_id: self.approval_id,
            masked_arguments: None,
            duration_ms: self.elapsed_ms(),
        }
    }
}

pub(super) fn validate_against(d: &ToolDescriptor, args: &Value) -> Result<(), ToolError> {
    let size = serde_json::to_string(args)
        .map(|s| s.len())
        .map_err(|e| ToolError::InvalidArguments(e.to_string()))?;
    if size > d.limits.max_input_bytes {
        return Err(ToolError::InvalidArguments(format!(
            "arguments are {size} bytes; the limit for {} is {}",
            d.id, d.limits.max_input_bytes
        )));
    }
    schema::validate(&d.input_schema, args)
        .map_err(|errors| ToolError::InvalidArguments(errors.join("; ")))
}

/// An approval only authorises the employee and workspace it was requested for.
pub(super) fn check_approval_usable(
    ctx: &ToolContext,
    request: &ApprovalRequest,
) -> Result<(), ToolError> {
    let id = request.id;
    match request.status {
        ApprovalStatus::Approved => {}
        ApprovalStatus::Pending => {
            return Err(ToolError::ApprovalState(format!(
                "approval {id} is still pending a human decision"
            )));
        }
        ApprovalStatus::Rejected => {
            return Err(ToolError::ApprovalState(format!(
                "approval {id} was rejected; the action will not run"
            )));
        }
        ApprovalStatus::Executed => {
            return Err(ToolError::ApprovalState(format!(
                "approval {id} has already been used"
            )));
        }
    }
    if request.employee_id != ctx.employee_id {
        return Err(ToolError::ApprovalState(format!(
            "approval {id} was granted to a different employee"
        )));
    }
    if request.workspace_root != ctx.workspace.root().to_string_lossy() {
        return Err(ToolError::ApprovalState(format!(
            "approval {id} was granted for a different workspace"
        )));
    }
    Ok(())
}

/// Tool names come from a model; keep what reaches logs and the audit table short and printable.
pub(super) fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

pub(super) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// Structured data is for the runtime, but it is still bounded.
pub(super) fn cap_data(data: Value, max_output_bytes: usize) -> Value {
    let budget = max_output_bytes.saturating_mul(4);
    match serde_json::to_string(&data) {
        Ok(s) if s.len() <= budget => data,
        Ok(s) => {
            json!({ "truncated": true, "reason": format!("structured data was {} bytes; limit is {budget}", s.len()) })
        }
        Err(e) => {
            json!({ "truncated": true, "reason": format!("structured data could not be serialized: {e}") })
        }
    }
}
