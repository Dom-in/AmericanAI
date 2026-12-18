//! Visible terminal windows the owner drives: the vendor's own login
//! command, and "Open in <agent>" for CLIs without a headless mode
//! (Freebuff).
//!
//! Only a verified human ([`HumanActor`]) can open one, never while the
//! emergency stop is engaged, and the window's process tree sits in a Job
//! Object so the emergency stop can kill it ([`TerminalHandle::terminate`]).
//! AmericanAI does not read the window's output and never touches the
//! credentials the CLI stores after sign-in.

use crate::auth::AuthMode;
use crate::connect::{path_var, probe_cwd};
use crate::env::{build_env, process_env};
use crate::error::{ExtAgentError, ExtResult};
use crate::paths::{Worktree, ensure_outside_worktree, resolve_executable};
use crate::spec::{
    ExternalAgentSpec, PLACEHOLDER_MODEL, PLACEHOLDER_PROMPT_FILE, PLACEHOLDER_WORKTREE,
};
use aai_security::HumanActor;
use std::ffi::OsString;
use std::path::Path;

/// A visible terminal the app keeps until it closes.
pub struct TerminalHandle {
    child: std::process::Child,
    #[cfg(windows)]
    guard: Option<crate::job::TreeGuard>,
}

impl TerminalHandle {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Whether the window has closed. Once closed the job is released
    /// without killing anything it started (a browser opened for sign-in).
    pub fn finished(&mut self) -> ExtResult<bool> {
        let done = self
            .child
            .try_wait()
            .map_err(|e| ExtAgentError::io("checking the terminal window", e))?
            .is_some();
        #[cfg(windows)]
        if done && let Some(guard) = self.guard.take() {
            guard.release();
        }
        Ok(done)
    }

    /// Emergency stop: kill the window and everything it started.
    pub fn terminate(&mut self) {
        #[cfg(windows)]
        if let Some(guard) = &self.guard {
            guard.terminate();
        }
        if let Err(e) = self.child.kill() {
            tracing::debug!(error = %e, "terminal already gone");
        }
    }
}

fn ensure_may_open(emergency_stopped: bool) -> ExtResult<()> {
    if emergency_stopped {
        return Err(ExtAgentError::PolicyDenied(
            "the emergency stop is engaged".into(),
        ));
    }
    Ok(())
}

/// Open the vendor CLI's own login command so the owner signs in on the
/// vendor's website.
pub fn open_login_window(
    spec: &ExternalAgentSpec,
    _owner: &HumanActor,
    emergency_stopped: bool,
) -> ExtResult<TerminalHandle> {
    ensure_may_open(emergency_stopped)?;
    spec.validate()?;
    spec.auth
        .ensure_allowed(AuthMode::VendorLogin, &spec.display_name)?;
    let login = spec.auth.login.as_ref().ok_or_else(|| {
        ExtAgentError::AuthNotReady(format!(
            "{} has no login command configured",
            spec.display_name
        ))
    })?;
    let exe = resolve_executable(&spec.executable, path_var().as_deref())?;
    spawn_visible(
        &exe,
        &login.args,
        &build_env(spec, &process_env, None),
        &probe_cwd(),
    )
}

/// "Open in <agent>": a visible terminal in the worktree that the owner
/// drives. The spec's arguments are used with `{worktree}` filled in; no
/// prompt and no key are passed.
pub fn open_in_terminal(
    spec: &ExternalAgentSpec,
    worktree: &Worktree,
    _owner: &HumanActor,
    emergency_stopped: bool,
) -> ExtResult<TerminalHandle> {
    ensure_may_open(emergency_stopped)?;
    spec.validate()?;
    spec.auth
        .ensure_allowed(spec.auth.mode, &spec.display_name)?;
    if spec
        .args
        .iter()
        .any(|a| a.contains(PLACEHOLDER_PROMPT_FILE) || a.contains(PLACEHOLDER_MODEL))
    {
        return Err(ExtAgentError::InvalidSpec(
            "an interactive terminal gets no {prompt_file} or {model}".into(),
        ));
    }
    let exe = resolve_executable(&spec.executable, path_var().as_deref())?;
    ensure_outside_worktree(&exe, worktree)?;
    let wt = worktree
        .path()
        .to_str()
        .ok_or_else(|| ExtAgentError::refused(worktree.path(), "path is not valid Unicode"))?;
    let args: Vec<String> = spec
        .args
        .iter()
        .map(|a| a.replace(PLACEHOLDER_WORKTREE, wt))
        .collect();
    spawn_visible(
        &exe,
        &args,
        &build_env(spec, &process_env, None),
        worktree.path(),
    )
}

#[cfg(windows)]
fn spawn_visible(
    exe: &Path,
    args: &[String],
    env: &[(OsString, OsString)],
    cwd: &Path,
) -> ExtResult<TerminalHandle> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_SUSPENDED};
    let mut child = std::process::Command::new(exe)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .creation_flags(CREATE_NEW_CONSOLE | CREATE_SUSPENDED)
        .spawn()
        .map_err(|e| ExtAgentError::Spawn {
            program: exe.display().to_string(),
            message: e.to_string(),
        })?;
    match crate::job::TreeGuard::attach_std(&child) {
        Ok(guard) => Ok(TerminalHandle {
            child,
            guard: Some(guard),
        }),
        Err(e) => {
            if let Err(kill) = child.kill() {
                tracing::error!(error = %kill, "failed to kill an unconfined terminal");
            }
            Err(e)
        }
    }
}

#[cfg(not(windows))]
fn spawn_visible(
    exe: &Path,
    _args: &[String],
    _env: &[(OsString, OsString)],
    _cwd: &Path,
) -> ExtResult<TerminalHandle> {
    Err(ExtAgentError::ProcessControl(format!(
        "opening a terminal window for {} is only implemented on Windows; run it yourself",
        exe.display()
    )))
}
