//! The tool registry and the gatekeeper.
//!
//! [`ToolRegistry::invoke`] is the single door through which a model's tool
//! request becomes an action. Every check on that path runs in code: a model
//! can ask for anything, but existence, permission, argument validity, the
//! approval policy and the emergency stop are decided here, and every attempt
//! is written to the audit log.

mod attempt;
mod destructive_gate;
mod edited;
mod exec;
mod grant_gate;
mod leave_gate;
mod net_gate;
mod orders;

pub use exec::HELD_BY_GUARD;

use crate::approval::{ApprovalId, ApprovalStore};
use crate::audit::{AuditDecision, AuditLog};
use crate::context::ToolContext;
use crate::descriptor::{PermissionSet, ToolDescriptor};
use crate::destructive::{Destructive, UndoSnapshot};
use crate::error::ToolError;
use crate::outgoing::CredentialVault;
use crate::output::{ToolResult, ToolStatus};
use crate::schema;
use crate::tool::{CallAssessment, Tool};
use crate::watch::CallWatch;
use aai_core::{ApprovalDecision, EventBus};
use aai_gateway::ToolSpec;
use attempt::{Attempt, check_approval_usable, validate_against};
use exec::Held;
use grant_gate::GrantStep;
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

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
    /// Takes undo snapshots before an approved destructive call runs.
    snapshots: Option<Arc<dyn UndoSnapshot>>,
    /// Told about every call that runs, and how it ended.
    watch: Option<Arc<dyn CallWatch>>,
}

/// A call that passed existence, permission, argument and assessment checks.
struct Vetted {
    tool: Arc<dyn Tool>,
    assessment: CallAssessment,
    /// The tool demands a person's approval for this call whatever the policy.
    requires_approval: bool,
    /// Set when the tool reports the call as destructive.
    destructive: Option<Destructive>,
}

impl ToolRegistry {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            tools: BTreeMap::new(),
            model_names: HashMap::new(),
            approvals: ApprovalStore::new(pool.clone()),
            audit: AuditLog::new(pool),
            events: None,
            snapshots: None,
            watch: None,
        }
    }

    /// Publish an event when a call is held for approval.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Tell `watch` about every call that runs (see [`CallWatch`]).
    pub fn with_call_watch(mut self, watch: Arc<dyn CallWatch>) -> Self {
        self.watch = Some(watch);
        self
    }

    /// Snapshot the files an approved destructive call touches before it
    /// runs (see [`crate::destructive`]).
    pub fn with_undo_snapshots(mut self, snapshots: Arc<dyn UndoSnapshot>) -> Self {
        self.snapshots = Some(snapshots);
        self
    }

    /// Recognise the credentials stored in the app in outgoing calls, and
    /// keep what is cut out of a held call there (see [`crate::outgoing`]).
    pub fn with_vault(mut self, vault: Arc<dyn CredentialVault>) -> Self {
        self.approvals.set_vault(vault);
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
    /// stop), hold for approval, or run with a timeout. A call that would send
    /// a credential off this computer is held for a person whatever the policy
    /// and the grants say (see [`crate::outgoing`]). A call to a host outside
    /// the network allowlist of the run's third-party packages (see
    /// [`crate::NetworkScope`]) is then held for a person, or refused when
    /// nobody can answer; grants never cover it. When the policy does
    /// not deny, the context's [`crate::GrantCheck`] is asked first: a hard
    /// refusal refuses, a matching grant runs the call (recorded on the audit
    /// row), anything else leaves the decision to the policy. Every outcome is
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
            ApprovalDecision::Deny => ApprovalDecision::Deny,
            // Destructive calls always ask, whatever the policy allows.
            _ if vetted.destructive.is_some() => ApprovalDecision::RequireApproval,
            ApprovalDecision::Allow if vetted.requires_approval => {
                ApprovalDecision::RequireApproval
            }
            other => other,
        };
        if matches!(decision, ApprovalDecision::Deny) {
            let reason = if ctx.emergency_stopped() {
                "emergency stop is engaged; no tools may run until it is lifted".to_string()
            } else {
                format!("the approval policy does not permit {risk:?}-risk actions")
            };
            return self
                .refuse(
                    attempt,
                    AuditDecision::DeniedPolicy,
                    ToolError::PolicyDenied(reason),
                )
                .await;
        }

        // What leaves this computer must not carry a credential unseen,
        // whatever the policy, the guard and the grants say.
        match self.check_outgoing(ctx, &vetted, &args).await {
            Ok(None) => {}
            Ok(Some(found)) => return self.hold_secret(attempt, vetted, found, args).await,
            Err(error) => {
                return self
                    .refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await;
            }
        }

        // Destructive calls always wait for a person, before the network
        // allowlist and before grants or install pre-approvals are asked: no
        // grant can let one run unseen.
        if vetted.destructive.is_some() {
            return self.hold_destructive(attempt, vetted, risk, args).await;
        }

        // The network allowlist of the run's third-party packages: checked in
        // code, before grants, which never widen it. A person can approve the
        // one call; with nobody to ask it is refused.
        if let Some(error) = net_gate::undeclared(ctx, &vetted, &args) {
            if let Some(hard) = grant_gate::hard_refused(ctx, &vetted, risk, &args) {
                return self
                    .refuse(attempt, AuditDecision::DeniedPolicy, hard)
                    .await;
            }
            if net_gate::person_can_answer(ctx) {
                let held = Held {
                    descriptor: &descriptor,
                    assessment: &vetted.assessment,
                    risk,
                    note: Some(error.to_string()),
                    destructive: false,
                    outgoing: None,
                };
                return self.hold_for_approval(attempt, held, args).await;
            }
            self.publish_network_refusal(ctx, &descriptor.id, &error);
            return self
                .refuse(attempt, AuditDecision::DeniedPermission, error)
                .await;
        }

        // Standing and run grants: checked in code, after vetting, never
        // when the policy or the emergency stop denies.

        let (note, decision) = match self
            .consult_grants(ctx, &vetted, risk, &args, decision)
            .await
        {
            GrantStep::Run { grant_id } => {
                attempt.grant_id = Some(grant_id.clone());
                let result = self
                    .run(attempt, vetted.tool, args, AuditDecision::Allowed)
                    .await;
                if let Some(grants) = &ctx.grants {
                    grants.call_finished(&grant_id, &result).await;
                }
                return result;
            }
            GrantStep::Refuse(error) => {
                return self
                    .refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await;
            }
            GrantStep::Policy { note } => (note, decision),
            GrantStep::Hold { note } => (Some(note), ApprovalDecision::RequireApproval),
        };

        if matches!(decision, ApprovalDecision::RequireApproval) {
            let held = Held {
                descriptor: &descriptor,
                assessment: &vetted.assessment,
                risk,
                note,
                destructive: false,
                outgoing: None,
            };
            self.hold_for_approval(attempt, held, args).await
        } else {
            self.run(attempt, vetted.tool, args, AuditDecision::Allowed)
                .await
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

        let (arguments, seen_secrets) = match self.unseal(&request).await {
            Ok(exact) => exact,
            Err(error) => {
                let mut attempt = Attempt::new(ctx, &request.tool, &request.arguments);
                attempt.approval_id = Some(approval_id);
                return self
                    .refuse(attempt, AuditDecision::DeniedApproval, error)
                    .await;
            }
        };

        // A person approved this exact call: the hosts it names join the run's
        // network allowlist for this execution only, so its redirect hops are
        // still checked against the allowlist plus those hosts.
        let widened = net_gate::approved_context(self, ctx, &request.tool, &arguments);
        let mut ctx = widened.unwrap_or_else(|| ctx.clone());
        ctx.secrets_allowed = seen_secrets.is_some();
        ctx.allowed_state = seen_secrets.as_ref().and_then(|s| s.state.clone());
        let ctx = &ctx;
        let mut attempt = Attempt::new(ctx, &request.tool, &arguments);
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
        let vetted = match self.vet(ctx, &request.tool, &arguments, &mut attempt) {
            Ok(v) => v,
            Err((decision, error)) => return self.refuse(attempt, decision, error).await,
        };
        if request.outgoing.is_some() {
            // The stored description is the one without the secret.
            attempt.assessment = Some(CallAssessment {
                summary: request.summary.clone(),
                risk: request.risk,
                ..vetted.assessment.clone()
            });
        }
        match self
            .recheck_outgoing(ctx, &vetted, &arguments, seen_secrets.as_ref())
            .await
        {
            Ok(found) => attempt.secrets = found,
            // Refused before the claim, like everything below.
            Err(error) => {
                return self
                    .refuse(attempt, AuditDecision::DeniedPolicy, error)
                    .await;
            }
        }
        let risk = vetted.assessment.risk.max(vetted.tool.descriptor().risk);
        if let Some(error) = grant_gate::hard_refused(ctx, &vetted, risk, &arguments) {
            // Refused before the claim: the approval stays unused.
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        if let Err(error) = self.snapshot_destructive(ctx, &vetted).await {
            // Also before the claim: no snapshot, no destruction.
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }

        match self.approvals.claim(approval_id).await {
            Ok(true) => self.approvals.discard_hidden(&request).await,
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
            .run(attempt, vetted.tool, arguments, AuditDecision::Approved)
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
}
