//! External agent CLIs (aai-extagent): the vendor's own coding-agent CLI
//! (Claude Code, Gemini CLI, Copilot CLI, ...) run for an employee in its
//! worktree.
//!
//! Sign-in happens only in the vendor's own CLI, in a visible window the
//! owner drives, and only where the vendor's terms (as recorded in the spec)
//! allow it. RivoBot never reads the CLI's credential files or cookies and
//! never reports a quota the CLI does not expose. Every change here needs a
//! verified human and is audited.

mod accounts;
mod backup;
mod files;
mod gate;
mod handover;
mod launch;
mod own_folder;
mod permission;
mod place;
mod publish;
mod service;
mod sign_in;
mod staffing;
mod usage;
mod work;

pub use backup::{AtLimit, Backup, BackupCost, BackupView, LimitPlan, LimitPlanView, Unusable};
pub use handover::HandoverView;
pub use own_folder::{FolderState, TaskFolder};
pub(crate) use permission::{HidePermissionTool, PermissionTool, Waiting};
pub use permission::{RunPermissions, TOOL_ID as PERMISSION_TOOL};
pub use place::{PlaceChoice, PlaceRepo, TaskWorkPlace, TrustAsk};
pub use service::ExtAgents;
pub use sign_in::{SignInResult, SignInRunning, VendorPage, VendorSignInView};
pub use staffing::ExtAgentRepo;
pub(crate) use staffing::{confirm_if_owner, forget_agent_app, staffed_on};
pub use usage::ObservedUsage;
pub(crate) use usage::{observed, reported_reset, waiting_for_reset};
pub(crate) use work::ExtWork;

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::{
    API_KEY_EXPOSURE_WARNING, ApprovalRecord, AuthMode, CUSTOM_CLI_WARNING, ConnectionStatus,
    Detection, ExternalAgentSpec, FileWork, OwnFolder, PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT,
    RunOutcome, StoredSpec, Worktree, connection_status, detect, open_login_window, presets,
};
use aai_security::{Action, Actor, Resource, Role};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;

/// Types the command layer passes through.
pub use aai_extagent::signin::{AccountState, Billing, SignInOptions, SignInVia};
pub use aai_extagent::{ApprovalRecord as ExtApproval, ExternalAgentSpec as ExtAgentSpec};
pub use aai_extagent::{StoredSpec as StoredExtAgent, presets as ext_presets};

/// What the screen says when a CLI has reported no usage. Headroom is shown
/// only from what the vendor's CLI itself reports in its output during a
/// run (see [`usage`]); otherwise it is not available, never estimated.
pub const QUOTA_NOT_EXPOSED: &str = "Not available: this CLI has not reported its usage in a run. \
     RivoBot shows only what the CLI itself reports and never estimates.";

/// Account-based (the owner's own subscription, signed in through the
/// vendor's CLI) or API access (a key the owner stored), labelled plainly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    Account,
    ApiKey,
}

impl AccessKind {
    fn of(mode: AuthMode) -> Self {
        match mode {
            AuthMode::VendorLogin => Self::Account,
            AuthMode::ApiKey => Self::ApiKey,
        }
    }
}

/// One row of the external-agents screen.
#[derive(Debug, Clone, Serialize)]
pub struct ExtAgentView {
    pub spec: ExternalAgentSpec,
    /// The preset it is, while it keeps the preset's name: the screens show
    /// that name in the owner's language, `spec.display_name` otherwise.
    pub preset: Option<&'static str>,
    /// False for a preset the owner has not added yet.
    pub saved: bool,
    pub enabled: bool,
    pub access: AccessKind,
    /// A run may use the owner's own sign-in, account and plan (S138): only
    /// the owner sets it up, and the screens say so (S139).
    pub owners_sign_in: bool,
    /// The owner signs in to it, and its maker documents no way to keep
    /// several accounts apart: the screen says that there is one.
    pub one_account: bool,
    pub detection: Detection,
    pub connection: ConnectionStatus,
    /// The usage windows the CLI last reported in a run, and when; null
    /// when it never did (then `quota_note` says so).
    pub usage: Option<ObservedUsage>,
    pub quota_note: &'static str,
    /// Whether it can change files in a task, and who limits it.
    pub file_work: FileWork,
    /// Warnings the owner must have read (custom CLI, API-key exposure).
    pub warnings: Vec<&'static str>,
}

/// A sign-in window that was opened.
#[derive(Debug, Clone, Serialize)]
pub struct LoginWindow {
    pub agent_id: String,
    pub pid: u32,
    /// The spec's instructions for the owner, shown next to the window.
    pub instructions: String,
}

/// Whether `new` runs exactly what `old` runs: only the name, the sign-in
/// mode and the time limit may differ. A new time limit starts nothing by
/// itself: an approval is bound to the whole spec, so the owner is asked again.
fn runs_the_same(old: &ExternalAgentSpec, new: &ExternalAgentSpec) -> bool {
    let mut same = new.clone();
    same.display_name.clone_from(&old.display_name);
    same.auth.mode = old.auth.mode;
    same.timeout_secs = old.timeout_secs;
    &same == old
}

/// Refusal when someone other than the owner would put an agent app that
/// works on the owner's own sign-in (their account and plan) to work.
/// Shown as is; the app translates it.
pub const OWNERS_OWN_ACCOUNT: &str = "only the owner can do this: the agent app works on the owner's own account and plan, so ask the owner";

/// Refusal when someone other than the owner would accept, for the owner,
/// what an API key exposes to an agent app ([`API_KEY_EXPOSURE_WARNING`]).
/// Shown as is; the app translates it.
pub const OWNERS_KEY_WARNING: &str = "only the owner can do this: accepting what an API key exposes to the agent app is the owner's decision, so ask the owner";

/// Refusal when someone other than the owner would put the owner's own
/// ChatGPT plan to work. Shown as is; the app translates it.
pub const OWNERS_OWN_PLAN: &str =
    "only the owner can do this: it uses the owner's own ChatGPT plan, so ask the owner";

/// [`require_owner`] with the reason for a ChatGPT plan.
pub(crate) fn require_owner_of_plan(actor: &Actor) -> CoreResult<()> {
    require_owner(actor).map_err(|_| CoreError::PermissionDenied(OWNERS_OWN_PLAN.into()))
}

/// The owner, signed in: no admin, manager or member may connect, switch
/// on, approve or allow an agent app that runs on the owner's own sign-in.
pub(crate) fn require_owner(actor: &Actor) -> CoreResult<()> {
    match actor.human() {
        Some(h) if h.role() == Role::Owner => Ok(()),
        _ => Err(CoreError::PermissionDenied(OWNERS_OWN_ACCOUNT.into())),
    }
}

/// [`require_owner`] when a run of `spec` may use the owner's own sign-in.
fn require_owner_for(actor: &Actor, spec: &ExternalAgentSpec) -> CoreResult<()> {
    if may_use_owners_sign_in(spec) {
        require_owner(actor)?;
    }
    Ok(())
}

/// The right that allowing a launch of this program needs. Refused at once
/// for anyone but the owner when it runs on the owner's own sign-in.
fn right_to_allow(actor: &Actor, saved: Option<&StoredSpec>) -> CoreResult<Action> {
    let Some(saved) = saved else {
        return Ok(Action::ApproveCritical);
    };
    require_owner_for(actor, &saved.spec)?;
    let known = aai_extagent::argcheck::is_known_vendor(&saved.spec.executable);
    Ok(match known {
        true => Action::ApproveMedium,
        false => Action::ApproveCritical,
    })
}

/// Whether a run of `spec` may end up on the owner's own sign-in. Always on
/// the vendor's sign-in. With an API key too, unless the CLI is known to
/// ignore any stored sign-in: a CLI that finds no usable key may otherwise
/// fall back to the one in the owner's user profile (S138). Shown today
/// only for Claude Code with `--bare`, which never reads the claude.ai
/// login; anything else is treated as the owner's.
pub(crate) fn may_use_owners_sign_in(spec: &ExternalAgentSpec) -> bool {
    match spec.auth.mode {
        AuthMode::VendorLogin => true,
        AuthMode::ApiKey => !key_run_ignores_sign_in(spec),
    }
}

fn key_run_ignores_sign_in(spec: &ExternalAgentSpec) -> bool {
    let claude = std::path::Path::new(&spec.executable)
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("claude"));
    claude && spec.args.iter().any(|a| a == "--bare")
}

fn require_human(actor: &Actor, what: &str) -> CoreResult<()> {
    if actor.human().is_none() {
        return Err(CoreError::PermissionDenied(format!(
            "only the signed-in owner can {what}"
        )));
    }
    Ok(())
}

fn warnings_of(spec: &ExternalAgentSpec) -> Vec<&'static str> {
    let mut w = Vec::new();
    if !aai_extagent::argcheck::is_known_vendor(&spec.executable) {
        w.push(CUSTOM_CLI_WARNING);
    }
    if spec.auth.mode == AuthMode::ApiKey {
        w.push(API_KEY_EXPOSURE_WARNING);
    }
    w
}

/// What an external run needs besides the spec: who, where and what.
pub struct ExtRunInput {
    pub company: CompanyId,
    pub employee: EmployeeId,
    /// The run or task id; a held launch is retried with the same one.
    pub launch_ref: String,
    /// The connected repository (its id in aai-git).
    pub repository: String,
    /// The worktree is in a folder RivoBot made, without a repository.
    pub own_folder: Option<OwnFolder>,
    pub spec_id: String,
    /// Already validated against the company's worktree folder.
    pub worktree: Worktree,
    /// The whole task: objective, acceptance checks, constraints.
    pub prompt: String,
    /// The branch the PR targets, e.g. `origin/dev`.
    pub base_ref: Option<String>,
    /// How an Agent Client Protocol agent asks the owner for permission.
    /// `None`: it is told no every time.
    pub permissions: Option<Arc<RunPermissions>>,
}

impl AppCore {
    /// Stop the external work in `company` whose employee may no longer use
    /// the agent apps or, for a task, may no longer change files: the
    /// permission was taken back, the company stopped
    /// allowing it, or the employee was suspended or retired. Call it after
    /// such a change is saved: work is listed before the gate reads the
    /// permission, so work that starts in between is either seen here or
    /// refused there. Work whose permission cannot be read is stopped too.
    pub(crate) async fn stop_ext_work_no_longer_allowed(&self, company: CompanyId) {
        for r in self.ext_agents.running_in(company) {
            let allowed = match self.org.effective_tools(r.employee).await {
                Ok(tools) => {
                    let has = |p: &str| tools.iter().any(|t| t == p);
                    has(PERM_EXTERNAL_AGENT) && (!r.task || has(PERM_CHANGE_FILES))
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not read an employee's permissions; stopping their outside-app work");
                    false
                }
            };
            if !allowed {
                r.cancel.cancel();
            }
        }
    }

    /// A saved spec, or else the preset with that id.
    pub(crate) async fn ext_agent_spec(
        &self,
        id: &str,
    ) -> CoreResult<(ExternalAgentSpec, bool, bool)> {
        if let Some(s) = self.ext_agents.store.get_spec(id).await? {
            return Ok((s.spec, true, s.enabled));
        }
        presets::all()
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| (p, false, false))
            .ok_or_else(|| CoreError::not_found("external agent", id))
    }

    async fn ext_agent_view(
        &self,
        spec: ExternalAgentSpec,
        saved: bool,
        enabled: bool,
    ) -> ExtAgentView {
        let (detection, connection) = futures::join!(
            detect(&spec),
            connection_status(&spec, self.secrets.as_ref())
        );
        let connection = connection.unwrap_or_else(|e| ConnectionStatus::Unknown {
            reason: format!("the status check failed: {e}"),
        });
        let usage = usage::observed(&self.db, &spec.id)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(agent = %spec.id, error = %e, "the last reported usage could not be read");
                None
            });
        ExtAgentView {
            preset: aai_extagent::presets::preset_key(&spec),
            warnings: warnings_of(&spec),
            access: AccessKind::of(spec.auth.mode),
            owners_sign_in: may_use_owners_sign_in(&spec),
            file_work: aai_extagent::file_work(&spec),
            one_account: spec.auth.mode == AuthMode::VendorLogin
                && aai_extagent::accounts::profile_of(&spec)
                    .is_some_and(|p| p.account_folders.is_none()),
            spec,
            saved,
            enabled,
            detection,
            connection,
            usage,
            quota_note: QUOTA_NOT_EXPOSED,
        }
    }

    /// Saved specs, then the presets not added yet, each with whether its CLI
    /// is installed and signed in. Probes only run the CLI's fixed version
    /// and status commands; nothing is installed.
    pub async fn ext_agents_list(&self) -> CoreResult<Vec<ExtAgentView>> {
        let saved = self.ext_agents.store.list_specs().await?;
        let mut rows: Vec<(ExternalAgentSpec, bool, bool)> = saved
            .iter()
            .map(|s| (s.spec.clone(), true, s.enabled))
            .collect();
        for p in presets::all() {
            if !saved.iter().any(|s| s.spec.id == p.id) {
                rows.push((p, false, false));
            }
        }
        Ok(futures::future::join_all(
            rows.into_iter()
                .map(|(spec, saved, enabled)| self.ext_agent_view(spec, saved, enabled)),
        )
        .await)
    }

    async fn ext_agent_audit(&self, actor: &Actor, details: serde_json::Value) -> CoreResult<()> {
        self.security
            .require_and_record(
                actor,
                Action::AccountManage,
                &Resource::Account(None),
                details,
            )
            .await?;
        Ok(())
    }

    /// Add an agent, or rename one or change its sign-in mode. Only the owner
    /// or an admin may (`account.manage`). What a saved agent runs cannot be
    /// changed in place: remove it and add it again under a new id. The spec
    /// is validated (warnings must have been acknowledged) before anything is
    /// recorded; a changed spec needs a new first-use approval.
    pub async fn ext_agent_save(
        &self,
        actor: &Actor,
        spec: ExternalAgentSpec,
    ) -> CoreResult<StoredSpec> {
        require_human(actor, "add or change an external agent")?;
        require_owner_for(actor, &spec)?;
        // Only the owner accepts what an API key exposes to the app: the key
        // is the owner's, and so is what it costs.
        if spec.auth.mode == AuthMode::ApiKey && spec.api_key_exposure_acknowledged {
            require_owner(actor)
                .map_err(|_| CoreError::PermissionDenied(OWNERS_KEY_WARNING.into()))?;
        }
        let existing = self.ext_agents.store.get_spec(&spec.id).await?;
        let spec = accounts::with_known_folder(spec, existing.as_ref())?;
        spec.validate()?;
        let change = match &existing {
            None => "save",
            Some(old) if runs_the_same(&old.spec, &spec) => "save",
            Some(_) => "save_refused_changes_the_program",
        };
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": spec.id, "change": change,
                    "executable": spec.executable, "auth": spec.auth.mode.label() }),
        )
        .await?;
        if change != "save" {
            return Err(CoreError::Conflict(format!(
                "{} is already saved and this would change what it runs; remove it and add it again under a new name",
                spec.id
            )));
        }
        Ok(self.ext_agents.store.save_spec(&spec).await?)
    }

    pub async fn ext_agent_set_enabled(
        &self,
        actor: &Actor,
        id: &str,
        enabled: bool,
    ) -> CoreResult<StoredSpec> {
        require_human(actor, "turn an external agent on or off")?;
        if enabled {
            let (spec, _, _) = self.ext_agent_spec(id).await?;
            require_owner_for(actor, &spec)?;
        }
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": id, "change": "set_enabled", "enabled": enabled }),
        )
        .await?;
        self.ext_agents.store.set_enabled(id, enabled).await?;
        self.ext_agents
            .store
            .get_spec(id)
            .await?
            .ok_or_else(|| CoreError::not_found("external agent", id))
    }

    /// Remove a saved agent. Returns whether there was one.
    pub async fn ext_agent_remove(&self, actor: &Actor, id: &str) -> CoreResult<bool> {
        require_human(actor, "remove an external agent")?;
        if let Some(s) = self.ext_agents.store.get_spec(id).await?
            && s.spec.account_of.is_some()
        {
            return Err(CoreError::Invalid(
                "remove this account under Connect an AI: it is signed out there first".into(),
            ));
        }
        self.ext_agent_audit(actor, json!({ "external_agent": id, "change": "remove" }))
            .await?;
        Ok(self.ext_agents.store.delete_spec(id).await?)
    }

    /// Installed, version and sign-in state of one agent (saved or preset).
    pub async fn ext_agent_status(&self, id: &str) -> CoreResult<ExtAgentView> {
        let (spec, saved, enabled) = self.ext_agent_spec(id).await?;
        Ok(self.ext_agent_view(spec, saved, enabled).await)
    }

    /// Open the vendor CLI's own sign-in in a visible window. The owner signs
    /// in on the vendor's website; RivoBot never sees the password or token.
    pub async fn ext_agent_open_login(&self, actor: &Actor, id: &str) -> CoreResult<LoginWindow> {
        let human = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("only the signed-in owner can sign in to an agent".into())
        })?;
        require_owner(actor)?;
        let (spec, _, _) = self.ext_agent_spec(id).await?;
        // This window is not followed, so an account could be removed while
        // it is open and get its login afterwards.
        if spec.account_of.is_some() {
            return Err(CoreError::Invalid(
                "sign in to this account under Connect an AI".into(),
            ));
        }
        self.require_no_program_update()?;
        self.ext_agent_audit(
            actor,
            json!({ "external_agent": id, "change": "open_login" }),
        )
        .await?;
        let handle = open_login_window(&spec, human, self.is_stopped())?;
        let window = LoginWindow {
            agent_id: spec.id.clone(),
            pid: handle.pid(),
            instructions: spec
                .auth
                .login
                .as_ref()
                .map(|l| l.instructions.clone())
                .unwrap_or_default(),
        };
        self.ext_agents.keep_window(handle)?;
        Ok(window)
    }

    /// Mark (or unmark) a connected repository as trusted for agent CLIs that
    /// load hooks, MCP servers and permission rules from the repository. Even
    /// when trusted, a launch is refused when the branch changed that config.
    pub async fn ext_agent_set_repo_trusted(
        &self,
        actor: &Actor,
        company: CompanyId,
        repository: &str,
        trusted: bool,
    ) -> CoreResult<()> {
        require_human(actor, "trust a repository for external agents")?;
        self.org.get_company(company).await?;
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "external_agent": "repo_trusted", "repository": repository,
                        "trusted": trusted }),
            )
            .await?;
        self.db
            .settings()
            .set(&gate::repo_trusted_key(company, repository), &trusted)
            .await?;
        if trusted && let Err(e) = self.start_waiting_for_repository().await {
            tracing::warn!(error = %e, "tasks waiting for a trusted repository could not be started");
        }
        Ok(())
    }

    /// Launch approvals waiting for the owner.
    pub async fn ext_agent_approvals(&self) -> CoreResult<Vec<ApprovalRecord>> {
        Ok(self.ext_agents.store.pending_approvals().await?)
    }

    /// Approve or reject a launch request. Launching a known vendor CLI is a
    /// medium-risk action, so approving needs the medium approval right. Any
    /// other program (or one no longer saved) needs the critical right: the
    /// owner or an admin. Approving one that works on the owner's own
    /// sign-in is for the owner only. Anyone with the right may say no.
    /// Approving is refused while the emergency stop is engaged; the request
    /// stays waiting for the owner after the release.
    pub async fn ext_agent_decide(
        &self,
        actor: &Actor,
        id: &str,
        approve: bool,
    ) -> CoreResult<ApprovalRecord> {
        if approve {
            self.ensure_running()?;
        }
        require_human(actor, "decide an external agent launch")?;
        let request = self.ext_agents.store.get_approval(id).await?;
        let saved = self.ext_agents.store.get_spec(&request.spec_id).await?;
        let action = if approve {
            right_to_allow(actor, saved.as_ref())?
        } else {
            Action::ApprovalReject
        };
        self.security
            .require_and_record(
                actor,
                action,
                &Resource::Approval {
                    company: Some(request.company_id),
                    id: Some(id.to_string()),
                },
                json!({ "external_agent": request.spec_id, "approve": approve,
                        "employee_id": request.employee_id.to_string() }),
            )
            .await?;
        let decided = self.ext_agents.store.decide(id, approve).await?;
        self.go_on_after_launch_answer(&decided).await;
        Ok(decided)
    }

    /// Run an external agent for an employee (for the workforce). The run is
    /// cancelled by the emergency stop. `NeedsApproval` parks the task until
    /// the owner decides; retry with the same `launch_ref`.
    pub async fn ext_agent_run(&self, input: ExtRunInput) -> CoreResult<RunOutcome> {
        self.ext_agents
            .run(
                input,
                self.is_stopped(),
                &aai_extagent::CancellationToken::new(),
            )
            .await
    }
}
