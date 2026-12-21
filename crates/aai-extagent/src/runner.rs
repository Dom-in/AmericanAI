//! One external-agent run, end to end: policy, preparation, launch, parse,
//! change set, fenced report. One launch is one whole task; the CLI is never
//! used as a per-turn model endpoint for AmericanAI's own loop. (One answer in
//! the owner's chat is a launch of its own kind: [`crate::chat`].)

use crate::acp::{self, PermissionBroker};
use crate::auth::AuthMode;
use crate::connect::detect;
use crate::diff::{
    agent_files, change_set, changed_since, hidden_repo_config, is_repo_config_path,
};
use crate::env::{build_env, process_env};
use crate::error::{ExtAgentError, ExtResult};
use crate::files::{Limits, limits, too_old, without_tool_rules};
use crate::launch::{LaunchPlan, StdinSource, launch_watched};
use crate::paths::{PromptFile, Worktree, ensure_outside_worktree, locate_cli};
use crate::policy::{LaunchContext, LaunchDecision, LaunchGate, SpendCheck, check_launch};
pub use crate::report::{Denial, ExternalRunReport, Handover};
use crate::report::{STDERR_KEEP, build_report, limit_watch};
use crate::spec::{ExternalAgentSpec, OutputFormat, PromptDelivery, RunStyle};
use crate::store::{ApprovalRecord, ExtAgentStore};
use aai_gateway::SecretStore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Looks an environment variable up in the app's environment.
pub type EnvSource = Arc<dyn Fn(&str) -> Option<OsString> + Send + Sync>;

pub struct RunRequest {
    pub context: LaunchContext,
    pub spec_id: String,
    /// Already validated against the company's worktree folder.
    pub worktree: Worktree,
    /// The whole task: objective, acceptance checks, constraints.
    pub prompt: String,
    pub model: Option<String>,
    /// How hard the CLI's model should think; passed on only where the
    /// vendor documents a flag (see [`crate::effort`]).
    pub effort: Option<aai_core::effort::Effort>,
    /// Branch point (e.g. `origin/dev`). Required for CLIs that load
    /// repository config: a launch is refused when the branch or the
    /// working tree changed `.claude/`, `.mcp.json`, `.gemini/`, ...
    pub base_ref: Option<String>,
    /// Cancelled by the app on cancel, pause or emergency stop.
    pub cancel: CancellationToken,
    /// Puts the permission requests of an Agent Client Protocol agent to a
    /// person. `None`: every request is declined. Unused by other CLIs.
    pub permissions: Option<Arc<dyn PermissionBroker>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RunOutcome {
    Finished(Box<ExternalRunReport>),
    NeedsApproval {
        request: ApprovalRecord,
    },
    Denied {
        reason: String,
    },
    /// A folder AmericanAI made holds files the CLI would load as its own
    /// configuration or instructions, written by an earlier run or by hand.
    /// Nothing was started; a person looks at them first.
    AgentFiles {
        files: Vec<String>,
    },
    /// The owner has not allowed the employee to change files. Nothing was
    /// started.
    FilesNotAllowed,
    /// The installed CLI is too old to keep its changes inside the work
    /// folder (or does not say its version). Nothing was started.
    TooOld {
        found: String,
    },
    /// The login or key is at its concurrent-run cap. Not queued here.
    Busy {
        reason: String,
    },
    /// A spending limit stops it; nothing was started. Waits for
    /// `resumes_at` when the limit said when.
    OverBudget {
        reason: String,
        resumes_at: Option<chrono::DateTime<chrono::Utc>>,
        unchecked: bool,
    },
    /// A token limit applies and the CLI has no documented way to keep a
    /// run under one; nothing was started.
    NoRunLimit {
        reason: String,
    },
}

pub struct ExternalAgentRunner {
    pub(crate) store: ExtAgentStore,
    pub(crate) gate: Arc<dyn LaunchGate>,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) env: EnvSource,
    active: Arc<Mutex<HashMap<String, u32>>>,
}

/// Holds one concurrency slot until dropped.
pub(crate) struct Slot {
    key: String,
    active: Arc<Mutex<HashMap<String, u32>>>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        match self.active.lock() {
            Ok(mut map) => {
                if let Some(n) = map.get_mut(&self.key) {
                    *n = n.saturating_sub(1);
                }
            }
            Err(_) => tracing::error!(key = %self.key, "concurrency map poisoned; slot not freed"),
        }
    }
}

impl ExternalAgentRunner {
    pub fn new(
        store: ExtAgentStore,
        gate: Arc<dyn LaunchGate>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            store,
            gate,
            secrets,
            env: Arc::new(process_env),
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Replace where pass-through variables are read from (tests).
    pub fn with_env_source(mut self, env: EnvSource) -> Self {
        self.env = env;
        self
    }

    pub async fn run(&self, req: RunRequest) -> ExtResult<RunOutcome> {
        let stored =
            self.store
                .get_spec(&req.spec_id)
                .await?
                .ok_or_else(|| ExtAgentError::NotFound {
                    entity: "external agent",
                    id: req.spec_id.clone(),
                })?;
        let spec = &stored.spec;
        if spec.run_style == RunStyle::VisibleTerminalOnly {
            return Ok(RunOutcome::Denied {
                reason: format!(
                    "{} has no headless mode; only \"Open in terminal\" for the owner is offered",
                    spec.app_name()
                ),
            });
        }
        // The spending limits first: nothing is asked of the owner for a
        // run that could not start anyway.
        match self
            .gate
            .spending(
                req.context.company,
                req.context.employee,
                &req.context.launch_ref,
                crate::policy::run_token_ceiling(spec),
            )
            .await?
        {
            SpendCheck::Allowed => {}
            SpendCheck::OverBudget {
                reason,
                resumes_at,
                unchecked,
            } => {
                return Ok(RunOutcome::OverBudget {
                    reason,
                    resumes_at,
                    unchecked,
                });
            }
            SpendCheck::NoRunLimit { reason } => {
                return Ok(RunOutcome::NoRunLimit { reason });
            }
        }
        let consume =
            match check_launch(self.gate.as_ref(), &self.store, &stored, &req.context).await? {
                LaunchDecision::Allowed { consume } => consume,
                LaunchDecision::NeedsApproval { request } => {
                    return Ok(RunOutcome::NeedsApproval { request });
                }
                LaunchDecision::Denied { reason } => return Ok(RunOutcome::Denied { reason }),
                LaunchDecision::FilesNotAllowed => return Ok(RunOutcome::FilesNotAllowed),
            };
        let Some(_slot) = self.take_slot(spec)? else {
            return Ok(RunOutcome::Busy {
                reason: format!(
                    "{} is already running {} task(s) (counted over all accounts of the same app); the cap is {}",
                    spec.app_name(),
                    spec.max_concurrent_runs,
                    spec.max_concurrent_runs
                ),
            });
        };
        if spec.runs_repo_config()
            && let Some(own) = &req.context.own_folder
        {
            let files = agent_files(&req.worktree, own).await?;
            if !files.is_empty() {
                return Ok(RunOutcome::AgentFiles { files });
            }
        } else if spec.runs_repo_config()
            && let Some(reason) = self.repo_config_changed(spec, &req).await?
        {
            return Ok(RunOutcome::Denied { reason });
        }
        let (effort_args, effort_note) = crate::effort::args(spec, req.effort);
        let limits = limits(spec, req.context.own_folder.is_some());
        let (mut plan, _prompt_guard, _settings_guard, key) = self.prepare(spec, &req, &limits)?;
        plan.args.extend(effort_args);
        let cli_version = detect(spec).await.version;
        if let Some(found) = too_old(spec, cli_version.as_deref()) {
            return Ok(RunOutcome::TooOld { found });
        }
        if let Some(id) = consume {
            self.store.consume(&id).await?;
        }
        let (out, mut warnings, declined) =
            if spec.output_format == OutputFormat::AgentClientProtocol {
                acp::run(acp::AcpRun {
                    plan: &plan,
                    prompt: &req.prompt,
                    secret: key.as_deref(),
                    broker: req.permissions.clone(),
                    cancel: &req.cancel,
                })
                .await?
            } else {
                let out = launch_watched(&plan, &req.cancel, limit_watch(spec)).await?;
                (out, Vec::new(), 0)
            };
        warnings.extend(effort_note);
        let mut report = build_report(
            spec,
            &req.worktree,
            out,
            cli_version,
            warnings,
            key.as_deref(),
        )
        .await?;
        report.declined = declined;
        Ok(RunOutcome::Finished(Box::new(report)))
    }

    /// For CLIs that load repository config: refuse when the branch (since
    /// `base_ref`) or the uncommitted working tree changes it, so neither a
    /// contributor's branch nor an earlier run can widen the CLI's permissions.
    async fn repo_config_changed(
        &self,
        spec: &ExternalAgentSpec,
        req: &RunRequest,
    ) -> ExtResult<Option<String>> {
        let Some(base) = &req.base_ref else {
            return Ok(Some(format!(
                "{} loads repository config; the launch needs the branch's base to check it",
                spec.app_name()
            )));
        };
        let mut touched: Vec<String> = changed_since(&req.worktree, base)
            .await?
            .into_iter()
            .filter(|p| is_repo_config_path(p))
            .collect();
        let pending = change_set(&req.worktree, 1024).await?;
        touched.extend(
            pending
                .files
                .into_iter()
                .map(|f| f.path)
                .filter(|p| is_repo_config_path(p)),
        );
        // Ignored or index-masked config is invisible to `git status` but
        // still loaded by the CLI.
        touched.extend(hidden_repo_config(&req.worktree).await?);
        if touched.is_empty() {
            return Ok(None);
        }
        touched.sort();
        touched.dedup();
        Ok(Some(format!(
            "this branch changes agent configuration that {} would load ({}); the owner must \
             review and merge or remove it first",
            spec.app_name(),
            touched.join(", ")
        )))
    }

    pub(crate) fn take_slot(&self, spec: &ExternalAgentSpec) -> ExtResult<Option<Slot>> {
        let key = spec.concurrency_key().to_string();
        let mut map = self
            .active
            .lock()
            .map_err(|_| ExtAgentError::ProcessControl("concurrency map poisoned".into()))?;
        let n = map.entry(key.clone()).or_insert(0);
        if *n >= spec.max_concurrent_runs {
            return Ok(None);
        }
        *n += 1;
        Ok(Some(Slot {
            key,
            active: self.active.clone(),
        }))
    }

    /// Build the launch plan; the prompt and settings files live until the
    /// guards drop.
    fn prepare(
        &self,
        spec: &ExternalAgentSpec,
        req: &RunRequest,
        limits: &Limits,
    ) -> ExtResult<(LaunchPlan, PromptFile, Option<PromptFile>, Option<String>)> {
        let path_var = (self.env)("PATH");
        let exe = locate_cli(&spec.executable, path_var.as_deref(), &*self.env)?;
        ensure_outside_worktree(&exe, &req.worktree)?;
        let key = match spec.auth.mode {
            AuthMode::VendorLogin => None,
            AuthMode::ApiKey => {
                let cfg = spec.auth.key.as_ref().ok_or_else(|| {
                    ExtAgentError::AuthNotReady("no API key variable configured".into())
                })?;
                let key = self
                    .secrets
                    .get(&cfg.secret_ref)
                    .map_err(|e| ExtAgentError::Secret(e.to_string()))?
                    .filter(|k| !k.trim().is_empty())
                    .ok_or_else(|| {
                        ExtAgentError::AuthNotReady(format!(
                            "no API key is stored for {}",
                            spec.app_name()
                        ))
                    })?;
                Some(key)
            }
        };
        let prompt =
            PromptFile::write(&req.worktree, &format!("{}{}", req.prompt, limits.briefing))?;
        let mut args = without_tool_rules(spec).render_args(
            prompt.path(),
            req.worktree.path(),
            req.model.as_deref(),
        )?;
        args.extend(limits.args.iter().map(OsString::from));
        let settings = match &limits.settings {
            Some(text) => {
                let file = PromptFile::write_settings(&req.worktree, text)?;
                args.push("--settings".into());
                args.push(file.path().into());
                Some(file)
            }
            None => None,
        };
        let stdin = match spec.prompt_delivery {
            // The protocol client opens its own pipe and sends the task on it.
            PromptDelivery::FileArgument | PromptDelivery::Protocol => StdinSource::Null,
            PromptDelivery::Stdin => StdinSource::File(prompt.path().to_path_buf()),
        };
        let env_source = self.env.clone();
        let mut env = build_env(spec, &move |n| env_source(n), key.as_deref())?;
        env.extend(limits.env.iter().map(|(k, v)| (k.into(), v.into())));
        let plan = LaunchPlan {
            program: exe,
            args,
            cwd: req.worktree.path().to_path_buf(),
            env,
            stdin,
            timeout: Duration::from_secs(spec.timeout_secs),
            max_stdout_bytes: usize::try_from(spec.max_output_bytes).unwrap_or(usize::MAX),
            max_stderr_bytes: STDERR_KEEP,
        };
        Ok((plan, prompt, settings, key))
    }
}
