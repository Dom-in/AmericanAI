//! Recording what an employee's test command really ended with.
//!
//! [`TestWatch`] sits in the tool registry, around the process the app starts
//! itself. The employee has no tool that writes a result, and what they say
//! about a run is never read here.

use super::LiveTests;
use super::live::Tracked;
use crate::repo_actions::run::{clean_output, read_code};
use aai_git::{ManagedWorktree, WorktreeManager};
use aai_projectkit::actions::CodeState;
use aai_projectkit::testruns::{
    NewTestRun, TestCommand, TestRunEnd, TestRunStore, TestStatus, detect, read_counts,
};
use aai_tools::{CallWatch, ToolContext, ToolError, ToolOutput, Watched};
use async_trait::async_trait;
use serde_json::Value;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct TestWatch {
    store: TestRunStore,
    worktrees: WorktreeManager,
    live: LiveTests,
}

impl TestWatch {
    /// `worktrees` is only asked which work folders exist.
    pub fn new(store: TestRunStore, worktrees: WorktreeManager, live: LiveTests) -> Self {
        Self {
            store,
            worktrees,
            live,
        }
    }

    /// The work folder that holds `cwd`, by the app's own records.
    async fn work_folder(&self, cwd: &Path) -> Option<ManagedWorktree> {
        let cwd = std::fs::canonicalize(cwd).ok()?;
        match self.worktrees.list_active().await {
            Ok(all) => all
                .into_iter()
                .filter(|w| std::fs::canonicalize(&w.path).is_ok_and(|p| cwd.starts_with(p)))
                .max_by_key(|w| w.path.as_os_str().len()),
            Err(e) => {
                tracing::warn!(error = %e, "the work folders could not be read; a test run is not tied to a commit");
                None
            }
        }
    }
}

struct RunningTest {
    store: TestRunStore,
    command: TestCommand,
    /// The clone and the work folder, with the code there at the start.
    code: Option<(PathBuf, PathBuf, CodeState)>,
    tracked: Tracked,
}

#[async_trait]
impl CallWatch for TestWatch {
    async fn begin(&self, ctx: &ToolContext, tool: &str, args: &Value) -> Option<Box<dyn Watched>> {
        let command = detect(tool, args)?;
        let company = ctx.company_id?;
        // A folder the tool refuses: nothing will run.
        let cwd = ctx
            .workspace
            .resolve(args["cwd"].as_str().unwrap_or("."))
            .ok()?
            .abs()
            .to_path_buf();
        let place = self.work_folder(&cwd).await;
        let code = match &place {
            Some(w) if !command.elsewhere => read_code(&w.repo_root, &w.path)
                .await
                .map(|c| (w.repo_root.clone(), w.path.clone(), c)),
            _ => None,
        };
        let id = Uuid::now_v7();
        let tracked = self.live.track(id);
        let started = self
            .store
            .start(&NewTestRun {
                id,
                company,
                employee: ctx.employee_id,
                agent_run: ctx.run_id,
                task: ctx.task_id,
                repository: place.as_ref().and_then(|w| w.repository_id),
                command: clean_output(&command.text),
                folder: place
                    .as_ref()
                    .map_or(&cwd, |w| &w.path)
                    .display()
                    .to_string(),
                subfolder: place.as_ref().and_then(|w| below(&w.path, &cwd)),
                own_folder: ctx.task_id.is_some()
                    && place.as_ref().is_some_and(|w| w.task_id == ctx.task_id),
                commit: code.as_ref().map(|(_, _, c)| c.commit.clone()),
                uncommitted: code.as_ref().is_some_and(|(_, _, c)| c.uncommitted),
                started_at: aai_core::now(),
            })
            .await;
        if let Err(e) = started {
            tracing::error!(run = %ctx.run_id, error = %e, "an employee's test run could not be recorded; the tests still run");
            return None;
        }
        Some(Box::new(RunningTest {
            store: self.store.clone(),
            command,
            code,
            tracked,
        }))
    }
}

/// Where `cwd` is in `folder`, `/` separated; `None` at its top.
fn below(folder: &Path, cwd: &Path) -> Option<String> {
    let folder = std::fs::canonicalize(folder).ok()?;
    let cwd = std::fs::canonicalize(cwd).ok()?;
    let rest = cwd.strip_prefix(folder).ok()?.to_string_lossy();
    (!rest.is_empty()).then(|| rest.replace('\\', "/"))
}

#[async_trait]
impl Watched for RunningTest {
    async fn end(self: Box<Self>, outcome: &Result<ToolOutput, ToolError>) {
        let mut end = ended(outcome, self.command.reliable);
        // Only a result of the tests themselves is worth comparing later, and
        // only when the code stayed the same while they ran.
        if matches!(
            end.status,
            TestStatus::Passed | TestStatus::Failed | TestStatus::NoTests
        ) && let Some((clone, folder, before)) = &self.code
        {
            end.code_digest = read_code(clone, folder)
                .await
                .map(|after| after.digest)
                .filter(|d| *d == before.digest);
        }
        let id = self.tracked.id();
        if let Err(e) = self.store.finish(id, &end, aai_core::now()).await {
            tracing::error!(test_run = %id, error = %e, "the end of a test run could not be stored");
        }
        // Off the list only after the end is stored, or it would be taken for
        // a run the app lost.
        drop(self.tracked);
    }
}

fn ended(outcome: &Result<ToolOutput, ToolError>, reliable: bool) -> TestRunEnd {
    let mut end = TestRunEnd {
        status: TestStatus::NotStarted,
        exit_code: None,
        output: String::new(),
        output_cut: false,
        error: None,
        counts: None,
        code_digest: None,
    };
    match outcome {
        Ok(out) => {
            end.exit_code = out.data["exit_code"]
                .as_i64()
                .and_then(|c| i32::try_from(c).ok());
            end.output = clean_output(&out.content);
            end.output_cut = out.truncated;
            // A cut output may miss a summary.
            if !out.truncated {
                end.counts = read_counts(&end.output);
            }
            end.status = TestStatus::of_exit(end.exit_code, reliable, end.counts);
        }
        Err(ToolError::ProcessTimeout { partial_output, .. }) => {
            end.status = TestStatus::TimedOut;
            end.output = clean_output(partial_output);
            end.output_cut = true;
        }
        Err(ToolError::Timeout(_)) => end.status = TestStatus::TimedOut,
        Err(ToolError::Cancelled) => end.status = TestStatus::Stopped,
        Err(e) => end.error = Some(clean_output(&e.to_string())),
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn out(code: i64, text: &str, truncated: bool) -> Result<ToolOutput, ToolError> {
        let mut o = ToolOutput::text(text).with_data(json!({ "exit_code": code }));
        o.truncated = truncated;
        Ok(o)
    }

    #[test]
    fn the_status_comes_from_how_the_process_ended() {
        let status = |o, reliable| ended(&o, reliable).status;
        assert_eq!(status(out(0, "", false), true), TestStatus::Passed);
        assert_eq!(status(out(1, "", false), true), TestStatus::Failed);
        assert_eq!(status(out(0, "", false), false), TestStatus::Unclear);
        // Without an exit code there is no pass, whatever was printed.
        assert_ne!(
            status(Ok(ToolOutput::text("5 passed (1s)")), true),
            TestStatus::Passed
        );
        assert_eq!(status(Err(ToolError::Cancelled), true), TestStatus::Stopped);
        assert_eq!(
            status(Err(ToolError::Timeout(Duration::from_secs(1))), true),
            TestStatus::TimedOut
        );
        let missing = ended(&Err(ToolError::Execution("no such program".into())), true);
        assert_eq!(missing.status, TestStatus::NotStarted);
        assert!(missing.error.unwrap().contains("no such program"));
    }

    #[test]
    fn a_cut_output_gives_no_counts() {
        let text = "test result: ok. 5 passed; 0 failed; 0 ignored; finished in 0.0s";
        assert!(ended(&out(0, text, false), true).counts.is_some());
        assert!(ended(&out(0, text, true), true).counts.is_none());
    }
}
