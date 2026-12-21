//! Is the CLI installed, which version, is it signed in? Nothing here
//! installs anything, and nothing here reads the CLI's credential files.
//! The visible login and "Open in terminal" windows are in [`crate::terminal`].

use crate::auth::{Allowance, AuthMode, StatusCheck};
use crate::env::{build_env, process_env};
use crate::error::{ExtAgentError, ExtResult};
use crate::launch::{ExitKind, LaunchPlan, StdinSource, launch};
use crate::paths::locate_cli;
use crate::spec::{ExternalAgentSpec, RunStyle};
use aai_gateway::SecretStore;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const PROBE_OUTPUT_BYTES: usize = 16 * 1024;
/// Exit code of a launcher whose real CLI is not installed.
const LAUNCHER_NOT_FOUND: i32 = 127;

/// For the missing-tool popup: installed or not, and the version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    pub agent_id: String,
    pub installed: bool,
    pub path: Option<PathBuf>,
    /// First line of `--version` output, at most 200 characters.
    pub version: Option<String>,
    /// Why it is missing, or why the version could not be read.
    pub problem: Option<String>,
}

/// The Agents tab's connection state for one spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionStatus {
    SignedIn,
    NotSignedIn,
    KeySet,
    KeyNotSet,
    CliMissing {
        looked_for: String,
    },
    NotAllowedByVendorTerms {
        mode: AuthMode,
        reason: String,
    },
    /// The vendor has not confirmed this mode: "Unclear (ask vendor)".
    UnclearAskVendor {
        mode: AuthMode,
        reason: String,
    },
    /// No headless mode (Freebuff): only "Open in terminal" is offered.
    VisibleTerminalOnly,
    /// No documented status command, or it could not give an answer.
    Unknown {
        reason: String,
    },
}

pub(crate) fn path_var() -> Option<OsString> {
    std::env::var_os("PATH")
}

pub(crate) fn probe_cwd() -> PathBuf {
    std::env::temp_dir()
}

/// Locate the CLI and read its version. Never installs anything.
pub async fn detect(spec: &ExternalAgentSpec) -> Detection {
    let mut d = Detection {
        agent_id: spec.id.clone(),
        installed: false,
        path: None,
        version: None,
        problem: None,
    };
    let exe = match locate_cli(&spec.executable, path_var().as_deref(), &process_env) {
        Ok(p) => p,
        Err(e) => {
            d.problem = Some(e.to_string());
            return d;
        }
    };
    d.installed = true;
    d.path = Some(exe.clone());
    let plan = match probe_plan(spec, exe, &spec.version_args, VERSION_TIMEOUT) {
        Ok(plan) => plan,
        Err(e) => {
            d.problem = Some(e.to_string());
            return d;
        }
    };
    match launch(&plan, &CancellationToken::new()).await {
        Ok(out) if out.exit == ExitKind::TimedOut => {
            d.problem = Some("the version command timed out".into());
        }
        Ok(out) => {
            let text = if out.stdout.trim().is_empty() {
                &out.stderr
            } else {
                &out.stdout
            };
            let first: Option<String> = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(200).collect());
            if out.success() {
                d.version = first;
            } else {
                // An error message is never shown as the version.
                let said = first.map(|l| format!(": {l}")).unwrap_or_default();
                d.problem = Some(format!(
                    "the version command exited with {:?}{said}",
                    out.exit
                ));
                // 127 is "command not found": a launcher on PATH whose real
                // CLI is missing (VS Code's `copilot` shim does this).
                if out.exit == ExitKind::Exited(Some(LAUNCHER_NOT_FOUND)) {
                    d.installed = false;
                }
            }
        }
        Err(e) => d.problem = Some(e.to_string()),
    }
    d
}

/// A probe (version or status) runs in the temp folder, with the spec's
/// environment but never a key.
pub(crate) fn probe_plan(
    spec: &ExternalAgentSpec,
    program: PathBuf,
    args: &[String],
    timeout: Duration,
) -> ExtResult<LaunchPlan> {
    Ok(LaunchPlan {
        program,
        args: args.iter().map(OsString::from).collect(),
        cwd: probe_cwd(),
        env: build_env(spec, &process_env, None)?,
        stdin: StdinSource::Null,
        timeout,
        max_stdout_bytes: PROBE_OUTPUT_BYTES,
        max_stderr_bytes: PROBE_OUTPUT_BYTES,
    })
}

/// The connection state shown in the Agents tab.
pub async fn connection_status(
    spec: &ExternalAgentSpec,
    secrets: &dyn SecretStore,
) -> ExtResult<ConnectionStatus> {
    let mode = spec.auth.mode;
    match spec.auth.allowance(mode) {
        Allowance::Allowed => {}
        Allowance::NotAllowed { reason } => {
            return Ok(ConnectionStatus::NotAllowedByVendorTerms {
                mode,
                reason: reason.clone(),
            });
        }
        Allowance::Unclear { reason } => {
            return Ok(ConnectionStatus::UnclearAskVendor {
                mode,
                reason: reason.clone(),
            });
        }
    }
    let exe = match locate_cli(&spec.executable, path_var().as_deref(), &process_env) {
        Ok(p) => p,
        Err(ExtAgentError::CliMissing { looked_for, .. }) => {
            return Ok(ConnectionStatus::CliMissing { looked_for });
        }
        Err(e) => return Err(e),
    };
    if spec.run_style == RunStyle::VisibleTerminalOnly {
        return Ok(ConnectionStatus::VisibleTerminalOnly);
    }
    match mode {
        AuthMode::ApiKey => {
            let key = spec
                .auth
                .key
                .as_ref()
                .ok_or_else(|| ExtAgentError::AuthNotReady("no API key configured".into()))?;
            let stored = secrets
                .get(&key.secret_ref)
                .map_err(|e| ExtAgentError::Secret(e.to_string()))?;
            Ok(if stored.is_some_and(|k| !k.trim().is_empty()) {
                ConnectionStatus::KeySet
            } else {
                ConnectionStatus::KeyNotSet
            })
        }
        AuthMode::VendorLogin => match &spec.auth.status {
            None => {
                // Without a status command, at least confirm the CLI itself
                // answers (a launcher on PATH may front a missing CLI).
                let d = detect(spec).await;
                if !d.installed {
                    return Ok(ConnectionStatus::CliMissing {
                        looked_for: d.problem.unwrap_or_else(|| spec.executable.clone()),
                    });
                }
                Ok(ConnectionStatus::Unknown {
                    reason: "this CLI has no documented sign-in status command; open the login \
                         window if a run reports that it is not signed in"
                        .into(),
                })
            }
            Some(check) => run_status_check(spec, exe, check).await,
        },
    }
}

async fn run_status_check(
    spec: &ExternalAgentSpec,
    exe: PathBuf,
    check: &StatusCheck,
) -> ExtResult<ConnectionStatus> {
    let plan = probe_plan(
        spec,
        exe,
        &check.args,
        Duration::from_secs(check.timeout_secs),
    )?;
    let out = launch(&plan, &CancellationToken::new()).await?;
    // The output is only searched for the markers, then dropped: it may name
    // the signed-in account and is not stored or shown to a model.
    Ok(interpret_status(check, &out.exit, &out.stdout, &out.stderr))
}

/// Exit code and markers into a state.
pub fn interpret_status(
    check: &StatusCheck,
    exit: &ExitKind,
    stdout: &str,
    stderr: &str,
) -> ConnectionStatus {
    let code = match exit {
        ExitKind::TimedOut | ExitKind::Stopped { .. } => {
            return ConnectionStatus::Unknown {
                reason: "the status command timed out".into(),
            };
        }
        ExitKind::Exited(code) => *code,
        // Only a protocol conversation ends this way; a status command has none.
        ExitKind::TurnEnded => None,
    };
    let has = |m: &str| stdout.contains(m) || stderr.contains(m);
    if check.signed_out_marker.as_deref().is_some_and(has) {
        return ConnectionStatus::NotSignedIn;
    }
    let code_ok = code.is_some_and(|c| check.signed_in_exit_codes.contains(&c));
    let marker_ok = check.signed_in_marker.as_deref().is_none_or(has);
    if code_ok && marker_ok {
        ConnectionStatus::SignedIn
    } else {
        ConnectionStatus::NotSignedIn
    }
}
