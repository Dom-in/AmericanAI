//! Shared checks of the tools: emergency stop, launch planning and per-run limits.

use super::util::{canonical_exe, lock, same_path, str_arg};
use super::{LaunchPlan, Origin, Session, WintestToolset};
use aai_core::id::RunId;
use aai_tools::{ToolContext, ToolError};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl WintestToolset {
    // ---- shared helpers for the tools ----

    pub(super) fn stopped(&self, ctx: &ToolContext) -> Result<(), ToolError> {
        if ctx.emergency_stopped() {
            return Err(ToolError::PolicyDenied(
                "emergency stop is engaged; applications under test were closed".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn plan_launch(
        &self,
        ctx: &ToolContext,
        args: &Value,
    ) -> Result<LaunchPlan, ToolError> {
        let program = str_arg(args, "program")?.trim();
        let launch_args: Vec<String> = args
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if let Ok(resolved) = ctx.workspace.resolve(program) {
            let path = resolved.abs().to_path_buf();
            let canonical = canonical_exe(&path)?;
            return Ok(LaunchPlan {
                program: canonical,
                args: launch_args,
                origin: Origin::WorkspaceBuild,
                pinned: None,
                note: None,
            });
        }
        let path = Path::new(program);
        if !path.is_absolute() {
            return Err(ToolError::InvalidArguments(format!(
                "program {program:?} must be a path inside the company workspace or an absolute path to an .exe"
            )));
        }
        let canonical = canonical_exe(path)?;
        let approved = ctx.company_id.and_then(|c| {
            self.approved_apps(c)
                .into_iter()
                .find(|a| same_path(&a.path, &canonical))
        });
        let plan = match approved {
            Some(a) if a.allow_args || launch_args.is_empty() => LaunchPlan {
                program: canonical,
                args: launch_args,
                origin: Origin::ApprovedList,
                pinned: a.sha256,
                note: None,
            },
            Some(_) => LaunchPlan {
                program: canonical,
                args: launch_args,
                origin: Origin::Unapproved,
                pinned: None,
                note: Some("approved without arguments, but arguments were given"),
            },
            None => LaunchPlan {
                program: canonical,
                args: launch_args,
                origin: Origin::Unapproved,
                pinned: None,
                note: None,
            },
        };
        Ok(plan)
    }

    pub(super) fn check_launch_limits(&self, run: RunId) -> Result<(), ToolError> {
        let limits = self.inner.limits;
        let runs = lock(&self.inner.runs);
        let total: usize = runs.values().map(|s| s.apps.len()).sum();
        if total >= limits.max_open_apps_total {
            return Err(ToolError::PolicyDenied(format!(
                "{total} applications are already open under test (limit {}); close one first",
                limits.max_open_apps_total
            )));
        }
        if let Some(state) = runs.get(&run) {
            if state.apps.len() >= limits.max_open_apps_per_run {
                return Err(ToolError::PolicyDenied(format!(
                    "this run already has {} applications open (limit {}); close one with app.close first",
                    state.apps.len(),
                    limits.max_open_apps_per_run
                )));
            }
            if state.launches >= limits.max_launches_per_run {
                return Err(ToolError::PolicyDenied(format!(
                    "this run has used all {} application launches it is allowed",
                    limits.max_launches_per_run
                )));
            }
        }
        Ok(())
    }

    /// Count one action of the run against its limit.
    pub(super) fn spend_action(
        &self,
        ctx: &ToolContext,
        screenshot: bool,
    ) -> Result<(), ToolError> {
        let limits = self.inner.limits;
        let mut runs = lock(&self.inner.runs);
        let state = runs.entry(ctx.run_id).or_default();
        if state.actions >= limits.max_actions_per_run {
            return Err(ToolError::PolicyDenied(format!(
                "this run has used all {} application actions it is allowed; record what you found and finish",
                limits.max_actions_per_run
            )));
        }
        if screenshot && state.screenshots >= limits.max_screenshots_per_run {
            return Err(ToolError::PolicyDenied(format!(
                "this run has taken all {} screenshots it is allowed",
                limits.max_screenshots_per_run
            )));
        }
        state.actions += 1;
        if screenshot {
            state.screenshots += 1;
        }
        Ok(())
    }

    pub(super) fn session(
        &self,
        ctx: &ToolContext,
        args: &Value,
    ) -> Result<Arc<Session>, ToolError> {
        let id = str_arg(args, "app_id")?;
        lock(&self.inner.runs)
            .get(&ctx.run_id)
            .and_then(|s| s.apps.get(id))
            .cloned()
            .ok_or_else(|| ToolError::NotFound {
                entity: "application launched by this run",
                id: id.to_string(),
            })
    }

    pub(super) fn next_id(&self, prefix: &str) -> String {
        format!(
            "{prefix}-{}",
            self.inner.next_id.fetch_add(1, Ordering::SeqCst)
        )
    }
}

pub(super) async fn kill_all(sessions: Vec<Arc<Session>>) {
    if sessions.is_empty() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        for s in sessions {
            if let Err(e) = s.process.kill() {
                tracing::error!(app = %s.id, pid = s.process.pid(), error = %e, "could not kill an application under test");
            }
        }
    })
    .await;
}
