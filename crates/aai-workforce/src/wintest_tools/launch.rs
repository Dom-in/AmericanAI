//! `app.launch`.

use super::limits::kill_all;
use super::util::{blocking, describe_exit, descriptor, lock, wt_error};
use super::{APP_CONTROL, Origin, Session, WintestToolset};
use aai_core::RiskLevel;
use aai_tools::{CallAssessment, Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use aai_wintest::{LaunchSpec, LaunchedProcess, WinTestError};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---- app.launch -------------------------------------------------------------------------

pub(super) struct AppLaunch {
    descriptor: ToolDescriptor,
    set: WintestToolset,
}

impl AppLaunch {
    pub(super) fn new(set: WintestToolset) -> Self {
        let descriptor = descriptor(
            "app.launch",
            "Launch application under test",
            "Start a Windows application to test it, and wait for its main window. `program` is either a path inside \
             the company workspace (a program you built) or the absolute path of an application on the company's \
             approved list; both run at once. Any other .exe is held until a person approves that exact launch. The \
             application runs in the company workspace folder, contained in a job that is killed when you close it, \
             when your work session ends, or on emergency stop. Returns an app_id for the other app.* tools.",
            json!({
                "type": "object",
                "required": ["program"],
                "additionalProperties": false,
                "properties": {
                    "program": {"type": "string", "minLength": 1, "maxLength": 1024, "description": "Workspace-relative or absolute path of the .exe."},
                    "args": {"type": "array", "maxItems": 32, "items": {"type": "string", "maxLength": 1024}, "description": "Command-line arguments."}
                }
            }),
            "The app_id, process id and main window, or why there is no window.",
            APP_CONTROL,
            Duration::from_secs(60),
            RiskLevel::Medium,
            Effect::External,
        );
        Self { descriptor, set }
    }
}

#[async_trait]
impl Tool for AppLaunch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let plan = self.set.plan_launch(ctx, args)?;
        self.set.check_launch_limits(ctx.run_id)?;
        Ok(CallAssessment {
            risk: match plan.origin {
                // A program inside the workspace may be repository content (a
                // committed or downloaded binary), so it is treated like
                // `shell.run` running project code: High risk, always held.
                Origin::Unapproved | Origin::WorkspaceBuild => RiskLevel::High,
                Origin::ApprovedList => RiskLevel::Medium,
            },
            extra_permissions: Vec::new(),
            summary: plan.describe(),
        })
    }

    fn requires_approval(&self, ctx: &ToolContext, args: &Value) -> bool {
        match self.set.plan_launch(ctx, args) {
            Ok(plan) => plan.origin != Origin::ApprovedList,
            Err(_) => true,
        }
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.set.stopped(ctx)?;
        let plan = self.set.plan_launch(ctx, &args)?;
        if let Some(expected) = plan.pinned.clone() {
            let p = plan.program.clone();
            let actual = blocking(move || {
                aai_wintest::evidence::sha256_file(&p)
                    .map(|(h, _)| h)
                    .map_err(wt_error)
            })
            .await?;
            if actual != expected {
                return Err(ToolError::PolicyDenied(format!(
                    "{} has changed since the owner approved it (SHA-256 differs); the owner must approve it again",
                    plan.program.display()
                )));
            }
        }
        // Reserve the launch under the lock, so concurrent calls cannot
        // exceed the limits.
        {
            self.set.check_launch_limits(ctx.run_id)?;
            let mut runs = lock(&self.set.inner.runs);
            let state = runs.entry(ctx.run_id).or_default();
            state.launches += 1;
            state.company = ctx.company_id;
        }
        let epoch = self.set.inner.stop_epoch.load(Ordering::SeqCst);
        let mut spec = LaunchSpec::new(&plan.program)
            .args(plan.args.clone())
            .start_in_background(true);
        spec.working_dir = Some(ctx.workspace.root().to_path_buf());
        let wait = self.set.inner.limits.window_wait;
        let (process, main) = blocking(move || {
            let process = LaunchedProcess::launch(&spec).map_err(wt_error)?;
            let main = match process.wait_for_main_window(wait) {
                Ok(w) => Ok(Some(w)),
                Err(WinTestError::Timeout { .. }) => Ok(None),
                Err(WinTestError::ProcessExited { .. }) => Err(process.try_exit().ok().flatten()),
                Err(e) => {
                    let _ = process.kill();
                    return Err(wt_error(e));
                }
            };
            Ok((process, main))
        })
        .await?;
        let main = match main {
            Ok(m) => m,
            Err(exit) => {
                let how = exit
                    .as_ref()
                    .map(describe_exit)
                    .unwrap_or_else(|| "exited".into());
                let _ = blocking(move || process.kill().map_err(wt_error)).await;
                return Err(ToolError::Execution(format!(
                    "{} {how} before showing a window. If it hands off to another process (some Store apps do), that \
                     process is outside the test harness and cannot be driven.",
                    plan.program.display()
                )));
            }
        };
        let id = self.set.next_id("app");
        let session = Arc::new(Session {
            id: id.clone(),
            program: plan.program.clone(),
            process,
            main: Mutex::new(main.as_ref().map(|w| w.handle)),
        });
        let pid = session.process.pid();
        {
            let mut runs = lock(&self.set.inner.runs);
            runs.entry(ctx.run_id)
                .or_default()
                .apps
                .insert(id.clone(), session.clone());
        }
        // An emergency stop that happened while the application was starting
        // must not leave it running.
        if ctx.emergency_stopped() || self.set.inner.stop_epoch.load(Ordering::SeqCst) != epoch {
            if let Some(state) = lock(&self.set.inner.runs).get_mut(&ctx.run_id) {
                state.apps.remove(&id);
            }
            kill_all(vec![session]).await;
            return Err(ToolError::PolicyDenied(
                "emergency stop was engaged while the application was starting; it was killed"
                    .into(),
            ));
        }
        let origin = match plan.origin {
            Origin::ApprovedList => "approved application",
            Origin::WorkspaceBuild => "program from the company workspace",
            Origin::Unapproved => "launch approved by a person",
        };
        let mut text = format!(
            "Launched {id} (pid {pid}, {origin}): {}.",
            plan.program.display()
        );
        match &main {
            Some(w) => text.push_str(&format!(
                "\nMain window: {:?} (class {:?}, {}x{} px). Use app.inspect with app_id {id:?} to read its controls.",
                w.title,
                w.class_name,
                w.bounds.width(),
                w.bounds.height()
            )),
            None => text.push_str(&format!(
                "\nNo window appeared within {} s; the process is still running. app.inspect will look again.",
                wait.as_secs()
            )),
        }
        Ok(ToolOutput::text(text)
            .with_data(json!({
                "app_id": id,
                "pid": pid,
                "program": plan.program,
                "window": main.as_ref().map(|w| json!({"title": w.title, "class": w.class_name})),
            }))
            .untrusted())
    }
}
