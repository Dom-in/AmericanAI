//! What must hold before a vendor CLI may start. Decided in code, never by
//! a model.
//!
//! 1. Emergency stop, company pause and employee pause refuse the launch.
//! 2. The spec must be enabled, valid, and use an auth mode the vendor's
//!    terms allow.
//! 3. The employee must hold [`PERM_EXTERNAL_AGENT`]. A CLI that may load
//!    hooks, MCP servers or permission rules from the repository
//!    ([`ExternalAgentSpec::runs_repo_config`]) runs only in a repository the
//!    owner marked trusted. (The runner also refuses when the branch or the
//!    working tree changed that configuration.)
//! 4. The first use of each exact spec (by digest) in a company needs the
//!    owner's approval; changing the spec needs a new one.
//! 5. A launch is [`RiskLevel::Medium`] (changes stay in the worktree and go
//!    through review), so the company's [`ApprovalPolicy`] decides on top:
//!    under `AlwaysAsk` every launch needs its own one-time approval.

use crate::error::ExtResult;
use crate::spec::{API_KEY_EXPOSURE_WARNING, CUSTOM_CLI_WARNING, ExternalAgentSpec, OutputFormat};
use crate::store::{ApprovalRecord, ApprovalScope, ApprovalState, ExtAgentStore, StoredSpec};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalDecision, ApprovalPolicy, RiskLevel};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Permission an employee needs to launch any external agent.
pub const PERM_EXTERNAL_AGENT: &str = "external_agent.run";

/// Risk of one launch, fed to the company's approval policy.
pub const LAUNCH_RISK: RiskLevel = RiskLevel::Medium;

/// The app's view of stop/pause state, permissions and policy.
#[async_trait]
pub trait LaunchGate: Send + Sync {
    fn emergency_stopped(&self) -> bool;
    async fn company_paused(&self, company: CompanyId) -> ExtResult<bool>;
    async fn employee_paused(&self, employee: EmployeeId) -> ExtResult<bool>;
    async fn employee_has_permission(&self, employee: EmployeeId, perm: &str) -> ExtResult<bool>;
    async fn approval_policy(&self, company: CompanyId) -> ExtResult<ApprovalPolicy>;
    /// Whether the owner marked this repository trusted for CLIs that load
    /// repository-supplied configuration.
    async fn repo_trusted(&self, company: CompanyId, repository: &str) -> ExtResult<bool>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchContext {
    pub company: CompanyId,
    pub employee: EmployeeId,
    /// Caller's key for this launch (run or task id), for one-time approvals.
    pub launch_ref: String,
    /// The connected repository the worktree belongs to (its id in aai-git).
    pub repository: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum LaunchDecision {
    /// Go. `consume` is a one-time approval to use up at launch.
    Allowed {
        consume: Option<String>,
    },
    /// Held for the owner; show this request in the approvals inbox.
    NeedsApproval {
        request: ApprovalRecord,
    },
    Denied {
        reason: String,
    },
}

fn denied(reason: impl Into<String>) -> ExtResult<LaunchDecision> {
    Ok(LaunchDecision::Denied {
        reason: reason.into(),
    })
}

pub async fn check_launch(
    gate: &dyn LaunchGate,
    store: &ExtAgentStore,
    stored: &StoredSpec,
    ctx: &LaunchContext,
) -> ExtResult<LaunchDecision> {
    let spec = &stored.spec;
    if gate.emergency_stopped() {
        return denied("the emergency stop is engaged");
    }
    if gate.company_paused(ctx.company).await? {
        return denied("the company is paused");
    }
    if gate.employee_paused(ctx.employee).await? {
        return denied("the employee is paused");
    }
    if !stored.enabled {
        return denied(format!("{} is disabled in settings", spec.display_name));
    }
    if let Err(e) = spec.validate() {
        return denied(e.to_string());
    }
    if let Err(e) = spec.auth.ensure_allowed(spec.auth.mode, &spec.display_name) {
        return denied(e.to_string());
    }
    if !gate
        .employee_has_permission(ctx.employee, PERM_EXTERNAL_AGENT)
        .await?
    {
        return denied(format!(
            "the employee lacks the {PERM_EXTERNAL_AGENT} permission"
        ));
    }
    if spec.runs_repo_config() && !gate.repo_trusted(ctx.company, &ctx.repository).await? {
        return denied(format!(
            "{} loads hooks, MCP servers and permission rules from the repository; mark this \
             repository trusted first",
            spec.display_name
        ));
    }
    let digest = spec.digest()?;

    let first_use = store
        .find_approval(ctx.company, &spec.id, &digest, ApprovalScope::Spec, "")
        .await?;
    match first_use.as_ref().map(|a| a.state) {
        Some(ApprovalState::Approved) => {}
        Some(ApprovalState::Rejected) => {
            return denied(format!(
                "the owner rejected {} with this configuration; change it to ask again",
                spec.display_name
            ));
        }
        Some(ApprovalState::Pending) | None => {
            let request = store
                .request_approval(
                    ctx.company,
                    &spec.id,
                    &digest,
                    ApprovalScope::Spec,
                    "",
                    ctx.employee,
                    &first_use_reason(stored),
                )
                .await?;
            return Ok(LaunchDecision::NeedsApproval { request });
        }
    }

    let policy = gate.approval_policy(ctx.company).await?;
    match policy.decide(LAUNCH_RISK, gate.emergency_stopped()) {
        ApprovalDecision::Allow => Ok(LaunchDecision::Allowed { consume: None }),
        ApprovalDecision::Deny => denied("denied by the company's approval policy"),
        ApprovalDecision::RequireApproval => {
            let latest = store
                .find_approval(
                    ctx.company,
                    &spec.id,
                    &digest,
                    ApprovalScope::Launch,
                    &ctx.launch_ref,
                )
                .await?;
            match latest {
                Some(a) if a.state == ApprovalState::Approved && !a.consumed => {
                    Ok(LaunchDecision::Allowed {
                        consume: Some(a.id),
                    })
                }
                Some(a) if a.state == ApprovalState::Rejected => {
                    denied("the owner rejected this launch")
                }
                _ => {
                    let request = store
                        .request_approval(
                            ctx.company,
                            &spec.id,
                            &digest,
                            ApprovalScope::Launch,
                            &ctx.launch_ref,
                            ctx.employee,
                            &format!(
                                "Run {} once in the employee's worktree (company policy asks for every change).",
                                spec.display_name
                            ),
                        )
                        .await?;
                    Ok(LaunchDecision::NeedsApproval { request })
                }
            }
        }
    }
}

/// What the owner is asked on first use. Plain about the trust boundary.
fn first_use_reason(stored: &StoredSpec) -> String {
    let spec: &ExternalAgentSpec = &stored.spec;
    let mut text = format!(
        "First use of external agent \"{}\" ({}). It runs the vendor's own CLI in the \
         employee's worktree with arguments {:?}. The CLI's own tools (file edits, \
         commands) run outside AmericanAI's per-tool approvals; the limits are the \
         worktree, this approval, and review of the resulting diff. Auth: {}.",
        spec.display_name,
        spec.executable,
        spec.args,
        spec.auth.mode.label()
    );
    if !crate::argcheck::is_known_vendor(&spec.executable) {
        text.push_str(&format!(" WARNING: {CUSTOM_CLI_WARNING}"));
    }
    if spec.auth.mode == crate::auth::AuthMode::ApiKey {
        text.push_str(&format!(" WARNING: {API_KEY_EXPOSURE_WARNING}"));
    }
    if spec.output_format == OutputFormat::AgentClientProtocol {
        text.push_str(
            " It speaks the Agent Client Protocol: when it asks for permission, the question \
             comes to a person and is never answered yes automatically. Whether it asks is up \
             to the agent.",
        );
    }
    if spec.runs_repo_config() {
        text.push_str(
            " It loads hooks, MCP servers and permission rules from the repository, so it \
             runs only in trusted repositories and never when the branch changed them.",
        );
    }
    text
}
