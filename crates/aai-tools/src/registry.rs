//! The tool registry and the gatekeeper.
//!
//! [`ToolRegistry::invoke`] is the single door through which a model's tool
//! request becomes an action. Every check on that path runs in code: a model
//! can ask for anything, but existence, permission, argument validity, the
//! approval policy and the emergency stop are decided here, and every attempt
//! is written to the audit log.

use crate::approval::{ApprovalId, ApprovalRequest, ApprovalStatus, ApprovalStore, args_digest};
use crate::audit::{AuditDecision, AuditLog, AuditOutcome, AuditRecord};
use crate::context::ToolContext;
use crate::descriptor::{PermissionSet, ToolDescriptor};
use crate::error::ToolError;
use crate::output::{
    InvocationId, ToolFailure, ToolOutput, ToolResult, ToolStatus, truncate_with_marker,
};
use crate::schema;
use crate::tool::{CallAssessment, Tool};
use aai_core::{ApprovalDecision, Event, EventBus, EventKind};
use aai_gateway::ToolSpec;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

/// Registry of tools plus the stores the gatekeeper writes to.
///
/// Build it once at startup (`new`, then `register` / `register_builtins`),
/// wrap it in an `Arc` and share it.
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
    /// Model-facing name (`fs_read`) -> tool id (`fs.read`).
    model_names: HashMap<String, String>,
    approvals: ApprovalStore,
    audit: AuditLog,
    events: Option<EventBus>,
}

/// A call that passed existence, permission, argument and assessment checks.
struct Vetted {
    tool: Arc<dyn Tool>,
    assessment: CallAssessment,
    /// The tool demands a person's approval for this call whatever the policy.
    requires_approval: bool,
}

/// Bookkeeping shared by every exit path of one invocation.
struct Attempt<'a> {
    id: InvocationId,
    started: Instant,
    ctx: &'a ToolContext,
    tool_name: String,
    digest: String,
    descriptor: Option<ToolDescriptor>,
    assessment: Option<CallAssessment>,
    approval_id: Option<ApprovalId>,
}

impl ToolRegistry {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            tools: BTreeMap::new(),
            model_names: HashMap::new(),
            approvals: ApprovalStore::new(pool.clone()),
            audit: AuditLog::new(pool),
            events: None,
        }
    }

    /// Publish an event when a call is held for approval.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Register a tool. Fails on a malformed descriptor, an input schema that
    /// uses unsupported keywords, or an id/model-name collision.
    pub fn register(&mut self, tool: impl Tool) -> Result<(), ToolError> {
        self.register_arc(Arc::new(tool))
    }

    pub fn register_arc(&mut self, tool: Arc<dyn Tool>) -> Result<(), ToolError> {
        let d = tool.descriptor();
        let id_ok = !d.id.is_empty()
            && d.id.len() <= 64
            && d.id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
            && !d.id.starts_with('.')
            && !d.id.ends_with('.');
        if !id_ok {
            return Err(ToolError::Registration(format!(
                "invalid tool id {:?}: use lowercase [a-z0-9_.], at most 64 chars",
                d.id
            )));
        }
        if d.permission.trim().is_empty() {
            return Err(ToolError::Registration(format!(
                "tool {} must declare a required permission",
                d.id
            )));
        }
        if d.timeout.is_zero() {
            return Err(ToolError::Registration(format!(
                "tool {} must declare a non-zero timeout",
                d.id
            )));
        }
        schema::check_schema(&d.input_schema)
            .map_err(|e| ToolError::Registration(format!("tool {}: {e}", d.id)))?;
        let model_name = d.model_name();
        if self.tools.contains_key(&d.id) || self.model_names.contains_key(&model_name) {
            return Err(ToolError::Registration(format!(
                "tool {} (model name {model_name}) is already registered",
                d.id
            )));
        }
        self.model_names.insert(model_name, d.id.clone());
        self.tools.insert(d.id.clone(), tool);
        Ok(())
    }

    /// Look a tool up by id (`fs.read`) or model-facing name (`fs_read`).
    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools
            .get(name)
            .or_else(|| self.model_names.get(name).and_then(|id| self.tools.get(id)))
    }

    /// Every registered tool, ordered by id.
    pub fn descriptors(&self) -> Vec<&ToolDescriptor> {
        self.tools.values().map(|t| t.descriptor()).collect()
    }

    /// Tools whose required permission the employee holds.
    pub fn descriptors_for(&self, permissions: &PermissionSet) -> Vec<&ToolDescriptor> {
        self.descriptors()
            .into_iter()
            .filter(|d| permissions.has(&d.permission))
            .collect()
    }

    /// The tool list to show a model acting for an employee with these permissions.
    pub fn specs_for(&self, permissions: &PermissionSet) -> Vec<ToolSpec> {
        self.descriptors_for(permissions)
            .into_iter()
            .map(ToolDescriptor::to_spec)
            .collect()
    }

    /// Validate arguments against a tool's declared schema without invoking it.
    pub fn validate_args(&self, tool: &str, args: &Value) -> Result<(), ToolError> {
        let tool = self
            .get(tool)
            .ok_or_else(|| ToolError::UnknownTool(tool.to_string()))?;
        validate_against(tool.descriptor(), args)
    }

    /// Human approval API: list, approve and reject held calls.
    pub fn approvals(&self) -> &ApprovalStore {
        &self.approvals
    }

    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    /// The gatekeeper. In order: the tool must exist; the employee must hold
    /// its permission; the arguments must satisfy its schema; the tool's own
    /// assessment may raise the risk or demand further permissions; then the
    /// company's approval policy decides between deny (always, under emergency
    /// stop), hold for approval, or run with a timeout. Every outcome is
    /// audited and returned as a [`ToolResult`]; nothing here panics.
    pub async fn invoke(&self, ctx: &ToolContext, tool: &str, args: Value) -> ToolResult {
        let mut attempt = Attempt::new(ctx, tool, &args);

        let vetted = match self.vet(ctx, tool, &args, &mut attempt) {
            Ok(v) => v,
            Err((decision, error)) => return self.refuse(attempt, decision, error).await,
        };
        let descriptor = vetted.tool.descriptor().clone();
        let risk = vetted.assessment.risk.max(descriptor.risk);

        // The tool's own demand for a person can only tighten the policy.
        let decision = match ctx.approval_policy.decide(risk, ctx.emergency_stopped()) {
            ApprovalDecision::Allow if vetted.requires_approval => {
                ApprovalDecision::RequireApproval
            }
            other => other,
        };
        match decision {
            ApprovalDecision::Deny => {
                let reason = if ctx.emergency_stopped() {
                    "emergency stop is engaged; no tools may run until it is lifted".to_string()
                } else {
                    format!("the approval policy does not permit {risk:?}-risk actions")
                };
                self.refuse(
                    attempt,
                    AuditDecision::DeniedPolicy,
                    ToolError::PolicyDenied(reason),
                )
                .await
            }
            ApprovalDecision::RequireApproval => {
                self.hold_for_approval(attempt, &descriptor, &vetted.assessment, risk, args)
                    .await
            }
            ApprovalDecision::Allow => {
                self.run(attempt, vetted.tool, args, AuditDecision::Allowed)
                    .await
            }
        }
    }

    /// Execute a request a human approved. Works exactly once per approval:
    /// the request is claimed atomically before the tool starts, so a second
    /// call (or a concurrent one) is refused. Permissions, argument validity,
    /// the emergency stop, the calling employee and the workspace are all
    /// re-checked at execution time; a failed check leaves the approval unused.
    pub async fn invoke_approved(&self, ctx: &ToolContext, approval_id: ApprovalId) -> ToolResult {
        let request = match self.approvals.get(approval_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                let mut attempt = Attempt::new(ctx, "(unknown approval)", &Value::Null);
                attempt.approval_id = Some(approval_id);
                let error = ToolError::NotFound {
                    entity: "approval request",
                    id: approval_id.to_string(),
                };
                return self
                    .refuse(attempt, AuditDecision::DeniedApproval, error)
                    .await;
            }
            Err(e) => {
                let attempt = Attempt::new(ctx, "(unknown approval)", &Value::Null);
                return self.refuse(attempt, AuditDecision::DeniedApproval, e).await;
            }
        };

        let mut attempt = Attempt::new(ctx, &request.tool, &request.arguments);
        attempt.approval_id = Some(approval_id);

        if let Err(error) = check_approval_usable(ctx, &request) {
            return self
                .refuse(attempt, AuditDecision::DeniedApproval, error)
                .await;
        }
        if ctx.emergency_stopped() {
            let error = ToolError::PolicyDenied(
                "emergency stop is engaged; the approved action was not run and remains approved"
                    .into(),
            );
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        let vetted = match self.vet(ctx, &request.tool, &request.arguments, &mut attempt) {
            Ok(v) => v,
            Err((decision, error)) => return self.refuse(attempt, decision, error).await,
        };

        match self.approvals.claim(approval_id).await {
            Ok(true) => {}
            Ok(false) => {
                let error = ToolError::ApprovalState(format!(
                    "approval {approval_id} is no longer available (already used or withdrawn)"
                ));
                return self
                    .refuse(attempt, AuditDecision::DeniedApproval, error)
                    .await;
            }
            Err(e) => return self.refuse(attempt, AuditDecision::DeniedApproval, e).await,
        }

        let result = self
            .run(
                attempt,
                vetted.tool,
                request.arguments.clone(),
                AuditDecision::Approved,
            )
            .await;
        let outcome = match result.status {
            ToolStatus::Success => "success".to_string(),
            _ => result
                .error
                .as_ref()
                .map(|e| e.code.clone())
                .unwrap_or_else(|| "error".to_string()),
        };
        if let Err(e) = self.approvals.record_outcome(approval_id, &outcome).await {
            // The action already ran and its audit row is authoritative; the
            // approval row keeps status `executed` with no outcome.
            tracing::error!(approval = %approval_id, error = %e, "failed to record approval outcome");
        }
        result
    }

    /// Existence, permission, schema and assessment checks, shared by both entry points.
    fn vet(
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
            tool.assess(ctx, args)
                .map(|a| (a, tool.requires_approval(ctx, args)))
        }))
        .map_err(|p| {
            (
                AuditDecision::DeniedPolicy,
                ToolError::Panicked(panic_message(p.as_ref())),
            )
        })?;
        let (assessment, requires_approval) = assessed.map_err(|e| {
            let decision = match &e {
                ToolError::InvalidArguments(_) => AuditDecision::InvalidArguments,
                ToolError::PermissionDenied { .. } | ToolError::SensitivePath { .. } => {
                    AuditDecision::DeniedPermission
                }
                _ => AuditDecision::DeniedPolicy,
            };
            (decision, e)
        })?;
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
        })
    }

    /// Audit and return a refusal. Nothing has run.
    async fn refuse(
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

    async fn hold_for_approval(
        &self,
        mut attempt: Attempt<'_>,
        descriptor: &ToolDescriptor,
        assessment: &CallAssessment,
        risk: aai_core::RiskLevel,
        args: Value,
    ) -> ToolResult {
        let ctx = attempt.ctx;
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
                let request = ApprovalRequest {
                    id: ApprovalId::new(),
                    tool: descriptor.id.clone(),
                    tool_version: descriptor.version.clone(),
                    arguments: args,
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
                };
                if let Err(e) = self.approvals.insert(&request).await {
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
                }),
            ));
        }

        let content = format!(
            "APPROVAL PENDING: this {risk:?}-risk action ({summary}) needs human approval before it can run. Nothing has been executed. \
             Approval request id: {id}. Do not retry the call or attempt the action another way; continue with other work or wait for the decision.",
            summary = request.summary,
            id = request.id
        );
        let mut result = attempt.result(ToolStatus::ApprovalPending, content, None);
        result.data =
            json!({ "approval_id": request.id, "risk": risk, "summary": request.summary });
        result
    }

    /// Run a vetted, permitted call with timeout, cancellation and panic isolation.
    async fn run(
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

        let limit = ctx
            .timeout
            .map_or(descriptor.timeout, |t| t.min(descriptor.timeout));
        let task_ctx = ctx.clone();
        let task_tool = Arc::clone(&tool);
        // A separate task isolates panics and lets a timed-out tool be dropped,
        // which is what releases (and thereby kills) any process tree it owns.
        let mut handle = tokio::spawn(async move { task_tool.execute(&task_ctx, args).await });

        let outcome: Result<ToolOutput, ToolError> = tokio::select! {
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
                let failure = ToolFailure::from(&error);
                record.error_code = Some(failure.code.clone());
                record.error = Some(failure.message.clone());
                attempt.result(ToolStatus::Error, String::new(), Some(failure))
            }
        };

        record.duration_ms = result.duration_ms;
        if let Err(e) = self.audit.finish(&record).await {
            // The row stays `started`, which itself marks the record as incomplete.
            tracing::error!(tool = %descriptor.id, invocation = %attempt.id, error = %e, "failed to finalise tool audit record");
        }
        result
    }
}

impl<'a> Attempt<'a> {
    fn new(ctx: &'a ToolContext, tool: &str, args: &Value) -> Self {
        Self {
            id: InvocationId::new(),
            started: Instant::now(),
            ctx,
            tool_name: printable(tool),
            digest: args_digest(args),
            descriptor: None,
            assessment: None,
            approval_id: None,
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn record(&self, decision: AuditDecision, outcome: AuditOutcome) -> AuditRecord {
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
            files_modified: Vec::new(),
            output_bytes: 0,
            truncated: false,
            duration_ms: self.elapsed_ms(),
        }
    }

    fn result(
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
            duration_ms: self.elapsed_ms(),
        }
    }
}

fn validate_against(d: &ToolDescriptor, args: &Value) -> Result<(), ToolError> {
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
fn check_approval_usable(ctx: &ToolContext, request: &ApprovalRequest) -> Result<(), ToolError> {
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
fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// Structured data is for the runtime, but it is still bounded.
fn cap_data(data: Value, max_output_bytes: usize) -> Value {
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
