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
//!    working tree changed that configuration.) In a folder AmericanAI made
//!    itself ([`LaunchContext::own_folder`]) no such mark exists: the runner
//!    refuses while there is any agent configuration in it, whoever wrote it.
//!    The employee must also be allowed to change files
//!    ([`PERM_CHANGE_FILES`]): a task is held before it starts, never run in
//!    the hope that no file needs changing.
//! 4. The first use of each exact spec (by digest) in a company needs the
//!    owner's approval; changing the spec needs a new one.
//! 5. A launch is [`RiskLevel::Medium`] (changes stay in the worktree and go
//!    through review), so the company's [`ApprovalPolicy`] decides on top:
//!    under `AlwaysAsk` every launch needs its own one-time approval.

use crate::error::ExtResult;
use crate::files::{FileWork, PERM_CHANGE_FILES, file_work};
use crate::spec::{API_KEY_EXPOSURE_WARNING, CUSTOM_CLI_WARNING, ExternalAgentSpec, OutputFormat};
use crate::store::{ApprovalRecord, ApprovalScope, ApprovalState, ExtAgentStore, StoredSpec};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalDecision, ApprovalPolicy, RiskLevel};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    async fn approval_policy(&self, employee: EmployeeId) -> ExtResult<ApprovalPolicy>;
    /// Whether the owner marked this repository trusted for CLIs that load
    /// repository-supplied configuration.
    async fn repo_trusted(&self, company: CompanyId, repository: &str) -> ExtResult<bool>;
    /// The company's and the employee's spending limits, asked before a run
    /// starts. `run_tokens` is the most tokens the run can use as the CLI
    /// documents it, `None` when it documents no such limit
    /// ([`run_token_ceiling`]). A run's cost is never known in advance.
    async fn spending(
        &self,
        company: CompanyId,
        employee: EmployeeId,
        launch_ref: &str,
        run_tokens: Option<u64>,
    ) -> ExtResult<SpendCheck>;
}

/// What the spending limits say about one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "spend", rename_all = "snake_case")]
pub enum SpendCheck {
    Allowed,
    /// A limit is reached, or the run's unknown cost is not allowed under a
    /// money limit, or the limits could not be read (`unchecked`).
    OverBudget {
        reason: String,
        /// When the limit's period resets, if that is what it waits for.
        resumes_at: Option<chrono::DateTime<chrono::Utc>>,
        unchecked: bool,
    },
    /// A token limit applies and the CLI documents no way to hold a whole
    /// run to a number of tokens, so no honest count exists.
    NoRunLimit {
        reason: String,
    },
}

/// The most tokens one run of `spec` can use, from the vendor's own
/// documentation; `None` when it documents no such limit. Today none does:
///
/// * Claude Code documents `--max-turns` ("Limit the number of agentic
///   turns", cli-reference) and `CLAUDE_CODE_MAX_OUTPUT_TOKENS` ("the
///   maximum number of output tokens for most requests", env-vars), checked
///   2026-12-21. Neither limits what each turn reads back in, and "most
///   requests" is not all of them, so turns times output is not a ceiling.
/// * The other presets' CLIs document no per-run token or turn limit that
///   is known here. Unknown means no ceiling.
pub fn run_token_ceiling(_spec: &ExternalAgentSpec) -> Option<u64> {
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchContext {
    pub company: CompanyId,
    pub employee: EmployeeId,
    /// Caller's key for this launch (run or task id), for one-time approvals.
    pub launch_ref: String,
    /// The connected repository the worktree belongs to (its id in aai-git).
    pub repository: String,
    /// The worktree is in a folder AmericanAI made itself, without a
    /// connected repository. There is nothing for the owner to trust, and
    /// nothing in it is trusted: instead of asking for the owner's mark, the
    /// runner refuses while the folder holds any agent configuration.
    #[serde(default)]
    pub own_folder: Option<OwnFolder>,
}

/// See [`LaunchContext::own_folder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnFolder {
    /// Other folders a CLI may read configuration from when it starts in the
    /// worktree: the ones above it, up to the company's folder, and the
    /// folder it was branched from.
    pub around: Vec<PathBuf>,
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
    /// The owner has not allowed this employee to change files.
    FilesNotAllowed,
}

fn denied(reason: impl Into<String>) -> ExtResult<LaunchDecision> {
    Ok(LaunchDecision::Denied {
        reason: reason.into(),
    })
}

/// The conditions every use of a vendor CLI must meet (1 to 3 above, without
/// the repository). `Some(reason)` refuses it.
async fn standing_refusal(
    gate: &dyn LaunchGate,
    stored: &StoredSpec,
    company: CompanyId,
    employee: EmployeeId,
) -> ExtResult<Option<String>> {
    let spec = &stored.spec;
    if gate.emergency_stopped() {
        return Ok(Some("the emergency stop is engaged".into()));
    }
    if gate.company_paused(company).await? {
        return Ok(Some("the company is paused".into()));
    }
    if gate.employee_paused(employee).await? {
        return Ok(Some("the employee is paused".into()));
    }
    if !stored.enabled {
        return Ok(Some(format!("{} is disabled in settings", spec.app_name())));
    }
    if let Err(e) = spec.validate() {
        return Ok(Some(e.to_string()));
    }
    if let Err(e) = spec.auth.ensure_allowed(spec.auth.mode, spec.app_name()) {
        return Ok(Some(e.to_string()));
    }
    if !gate
        .employee_has_permission(employee, PERM_EXTERNAL_AGENT)
        .await?
    {
        return Ok(Some(format!(
            "the employee lacks the {PERM_EXTERNAL_AGENT} permission"
        )));
    }
    Ok(None)
}

/// The owner's approval of this exact `digest` in this company. `None` when
/// it was given; otherwise what to answer, recording the request if needed.
async fn first_use(
    store: &ExtAgentStore,
    stored: &StoredSpec,
    digest: &str,
    company: CompanyId,
    employee: EmployeeId,
    ask: &str,
) -> ExtResult<Option<LaunchDecision>> {
    let spec = &stored.spec;
    let found = store
        .find_approval(company, &spec.id, digest, ApprovalScope::Spec, "", employee)
        .await?;
    Ok(match found.as_ref().map(|a| a.state) {
        Some(ApprovalState::Approved) => None,
        Some(ApprovalState::Rejected) => Some(LaunchDecision::Denied {
            reason: format!(
                "the owner rejected {} with this configuration; change it to ask again",
                spec.app_name()
            ),
        }),
        Some(ApprovalState::Pending) | None => {
            let request = store
                .request_approval(
                    company,
                    &spec.id,
                    digest,
                    ApprovalScope::Spec,
                    "",
                    employee,
                    ask,
                )
                .await?;
            Some(LaunchDecision::NeedsApproval { request })
        }
    })
}

/// Whether an employee may answer in the owner's chat through this CLI
/// ([`crate::chat`]). The same standing conditions as a launch, and an owner
/// approval of its own: `digest` covers the fixed chat arguments, so allowing
/// chat does not allow tasks, nor the other way round. An answer without
/// tools changes nothing, so it is [`RiskLevel::Low`].
pub(crate) async fn check_chat(
    gate: &dyn LaunchGate,
    store: &ExtAgentStore,
    stored: &StoredSpec,
    digest: &str,
    company: CompanyId,
    employee: EmployeeId,
) -> ExtResult<LaunchDecision> {
    if let Some(reason) = standing_refusal(gate, stored, company, employee).await? {
        return denied(reason);
    }
    let ask = format!(
        "Let employees of this company who work through \"{}\" answer in chat. Each answer \
         starts the vendor's own program ({}) without tools, in an empty folder, and uses your \
         plan's allowance. What you write in the chat is sent to the vendor.",
        stored.spec.app_name(),
        stored.spec.executable
    );
    if let Some(decision) = first_use(store, stored, digest, company, employee, &ask).await? {
        return Ok(decision);
    }
    let policy = gate.approval_policy(employee).await?;
    match policy.decide(RiskLevel::Low, gate.emergency_stopped()) {
        ApprovalDecision::Allow => Ok(LaunchDecision::Allowed { consume: None }),
        ApprovalDecision::Deny | ApprovalDecision::RequireApproval => {
            denied("denied by the company's approval policy")
        }
    }
}

/// The end of the refusal while the owner has not trusted the repository:
/// the app's name comes first.
pub const NOT_TRUSTED: &str = " loads hooks, MCP servers and permission rules from the \
     repository; mark this repository trusted first";

pub async fn check_launch(
    gate: &dyn LaunchGate,
    store: &ExtAgentStore,
    stored: &StoredSpec,
    ctx: &LaunchContext,
) -> ExtResult<LaunchDecision> {
    let spec = &stored.spec;
    if let Some(reason) = standing_refusal(gate, stored, ctx.company, ctx.employee).await? {
        return denied(reason);
    }
    if spec.runs_repo_config()
        && ctx.own_folder.is_none()
        && !gate.repo_trusted(ctx.company, &ctx.repository).await?
    {
        return denied(format!("{}{NOT_TRUSTED}", spec.app_name()));
    }
    if !gate
        .employee_has_permission(ctx.employee, PERM_CHANGE_FILES)
        .await?
    {
        return Ok(LaunchDecision::FilesNotAllowed);
    }
    let digest = spec.digest()?;

    let ask = first_use_reason(stored);
    if let Some(decision) =
        first_use(store, stored, &digest, ctx.company, ctx.employee, &ask).await?
    {
        return Ok(decision);
    }

    let policy = gate.approval_policy(ctx.employee).await?;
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
                    ctx.employee,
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
                                spec.app_name()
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
    let tools = if file_work(spec) == FileWork::Limited {
        "It may read and change files in the task's folder only. Commands, the web, hooks and \
         MCP servers are switched off. It enforces this itself, outside AmericanAI's per-tool \
         approvals; you review what it changed."
    } else {
        "The CLI's own tools (file edits, commands) run outside AmericanAI's per-tool \
         approvals; the limits are the worktree, this approval, and review of the resulting \
         diff."
    };
    let mut text = format!(
        "First use of external agent \"{}\" ({}). It runs the vendor's own CLI in the \
         employee's worktree with arguments {:?}. {tools} Auth: {}.",
        spec.app_name(),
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
