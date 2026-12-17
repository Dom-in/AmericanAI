//! The scenario runner: executes a [`TestScenario`] against the real
//! application and records what happened.
//!
//! Guarantees:
//!
//! * the application is really launched and driven - the resulting
//!   [`TestRun`] is the only kind of run labelled
//!   [`crate::evidence::TestKind::RealExecution`];
//! * every step has a timeout and the run has an overall timeout;
//! * a screenshot is captured automatically when a step fails;
//! * logs named by the scenario are always collected, and the application's
//!   process tree is always torn down - on success, failure, cancellation and
//!   panic alike (the Job Object dies with the session);
//! * raising the [`CancelFlag`] stops the run promptly with status `Aborted`.

use crate::bug::BugReport;
use crate::capture;
use crate::error::{Result, WinTestError};
use crate::evidence::{
    Environment, EvidenceFile, EvidenceKind, Measurement, RunStatus, StepOutcome, StepResult,
    TestRun, TestRunData,
};
use crate::logs::{self, CollectedLog, ErrorPatterns, ErrorScanner, LogQuery};
use crate::monitor::{FpsReading, FpsSource, FrameTimeLog, NoFpsSource, ResourceSampler};
use crate::process::{ExitInfo, LaunchedProcess};
use crate::scenario::{BugId, EvidenceId, StepAction, TestRunId, TestScenario, TestStep};
use crate::selector::Selector;
use crate::store::EvidenceStore;
use crate::types::{CancelFlag, Deadline, WindowHandle};
use crate::uia::{self, Acted, UiElement};
use crate::window::{self, WindowQuery};
use aai_core::id::{EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Who is running the test and for what. All optional: a run can be recorded
/// without belonging to a task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunContext {
    pub task_id: Option<TaskId>,
    /// The employee (AI tester) performing the test.
    pub tester: Option<EmployeeId>,
    /// Overrides the scenario's own `project_id` when set.
    pub project_id: Option<ProjectId>,
    /// Version of the application under test, as supplied (recorded, not verified).
    pub app_version: Option<String>,
}

/// Executes scenarios and records the results in the evidence store.
#[derive(Clone)]
pub struct ScenarioRunner {
    store: EvidenceStore,
    evidence_root: PathBuf,
    cancel: CancelFlag,
}

impl ScenarioRunner {
    /// `evidence_root` is the directory under which each run gets its own
    /// subdirectory (named after the run id) for screenshots and logs.
    pub fn new(store: EvidenceStore, evidence_root: impl Into<PathBuf>) -> Self {
        Self {
            store,
            evidence_root: evidence_root.into(),
            cancel: CancelFlag::new(),
        }
    }

    /// Share an existing emergency-stop flag (for example a global one).
    pub fn with_cancel_flag(mut self, cancel: CancelFlag) -> Self {
        self.cancel = cancel;
        self
    }

    /// The flag that aborts runs started by this runner.
    pub fn cancel_flag(&self) -> CancelFlag {
        self.cancel.clone()
    }

    pub fn store(&self) -> &EvidenceStore {
        &self.store
    }

    /// Run the scenario against the real application, persist the result and
    /// return it. `Err` means the run could not be carried out or recorded at
    /// all (invalid scenario, storage failure); a failing test is an `Ok` run
    /// with status `Failed`.
    pub async fn run(&self, scenario: &TestScenario, context: RunContext) -> Result<TestRun> {
        scenario.validate()?;
        let (scenario, root, cancel) = (
            scenario.clone(),
            self.evidence_root.clone(),
            self.cancel.clone(),
        );
        let run = tokio::task::spawn_blocking(move || execute(&scenario, &context, &root, &cancel))
            .await
            .map_err(|e| WinTestError::Io(format!("the scenario runner task failed: {e}")))??;
        self.store.save_run(&run).await?;
        tracing::info!(run = %run.id, scenario = %run.scenario_name, status = ?run.status, "test run recorded");
        Ok(run)
    }

    /// Run the scenario and, if it failed, file a bug report generated from
    /// the executed steps and their evidence.
    pub async fn run_and_report(
        &self,
        scenario: &TestScenario,
        context: RunContext,
    ) -> Result<(TestRun, Option<BugReport>)> {
        let run = self.run(scenario, context).await?;
        let bug = match run.status {
            RunStatus::Failed | RunStatus::Error => {
                let bug = BugReport::from_run(&run)?;
                self.store.file_bug(&bug).await?;
                Some(bug)
            }
            RunStatus::Passed | RunStatus::Aborted => None,
        };
        Ok((run, bug))
    }

    /// Re-run a scenario to re-test a bug: a pass marks it verified, a failure
    /// reopens it. An inconclusive run (harness error, aborted) is recorded
    /// but leaves the bug as it was, which the returned report shows.
    pub async fn retest(
        &self,
        bug_id: BugId,
        scenario: &TestScenario,
        context: RunContext,
    ) -> Result<(TestRun, BugReport)> {
        let Some(current) = self.store.get_bug(bug_id).await? else {
            return Err(WinTestError::NotFound(format!("bug report {bug_id}")));
        };
        let run = self.run(scenario, context).await?;
        let bug = match run.status {
            RunStatus::Passed | RunStatus::Failed => self.store.record_retest(bug_id, &run).await?,
            RunStatus::Error | RunStatus::Aborted => current,
        };
        Ok((run, bug))
    }
}

/// Execute a scenario on the calling thread without persisting anything.
/// Blocks for the duration of the run; call it from a blocking context.
pub fn execute(
    scenario: &TestScenario,
    context: &RunContext,
    evidence_root: &Path,
    cancel: &CancelFlag,
) -> Result<TestRun> {
    scenario.validate()?;
    let id = TestRunId::new();
    let dir = evidence_root.join(id.to_string());
    std::fs::create_dir_all(&dir).map_err(|e| WinTestError::io(dir.display(), e))?;

    let started_at = aai_core::now();
    let mut session = Session {
        scenario,
        dir,
        cancel: cancel.clone(),
        run_deadline: Instant::now() + Duration::from_millis(scenario.overall_timeout_ms),
        started_at,
        process: None,
        window: None,
        exit_expected: false,
        evidence: Vec::new(),
        measurements: Vec::new(),
        notes: Vec::new(),
    };
    let (steps, aborted) = session.run_steps();
    let exit = session.finish();

    let unexpected_crash = exit.as_ref().is_some_and(|e| e.crashed()) && !session.exit_expected;
    let status = if aborted {
        RunStatus::Aborted
    } else if steps.iter().any(|s| s.outcome == StepOutcome::Error) {
        RunStatus::Error
    } else if unexpected_crash || steps.iter().any(|s| s.outcome == StepOutcome::Failed) {
        RunStatus::Failed
    } else {
        RunStatus::Passed
    };
    let summary = summarise(
        status,
        &steps,
        exit.as_ref(),
        unexpected_crash,
        &session.notes,
    );

    Ok(TestRun::real_execution(TestRunData {
        id,
        scenario_id: Some(scenario.id),
        scenario_name: scenario.name.clone(),
        task_id: context.task_id,
        tester: context.tester,
        project_id: context.project_id.or(scenario.project_id),
        environment: Environment::detect(context.app_version.clone()),
        started_at,
        finished_at: aai_core::now(),
        status,
        summary,
        steps,
        measurements: session.measurements,
        evidence: session.evidence,
        exit,
    }))
}

fn summarise(
    status: RunStatus,
    steps: &[StepResult],
    exit: Option<&ExitInfo>,
    crashed: bool,
    notes: &[String],
) -> String {
    let passed = steps
        .iter()
        .filter(|s| s.outcome == StepOutcome::Passed)
        .count();
    let mut out = match status {
        RunStatus::Passed => format!("All {} steps passed.", steps.len()),
        RunStatus::Aborted => format!(
            "Aborted by emergency stop after {passed} of {} steps.",
            steps.len()
        ),
        RunStatus::Failed | RunStatus::Error => {
            match steps
                .iter()
                .find(|s| matches!(s.outcome, StepOutcome::Failed | StepOutcome::Error))
            {
                Some(f) => format!(
                    "Step {} of {} ({}) {}: {}",
                    f.index + 1,
                    steps.len(),
                    f.name,
                    if f.outcome == StepOutcome::Error {
                        "could not be carried out"
                    } else {
                        "failed"
                    },
                    f.error.as_deref().unwrap_or(&f.actual)
                ),
                None => format!(
                    "All {} steps passed, but the run did not end cleanly.",
                    steps.len()
                ),
            }
        }
    };
    if let Some(exit) = exit {
        if crashed {
            out.push_str(&format!(
                " The application crashed (exit code {:#x}).",
                exit.code
            ));
        } else if exit.terminated_by_harness {
            out.push_str(" The application was closed by the test harness.");
        } else {
            out.push_str(&format!(
                " The application exited with code {:#x}.",
                exit.code
            ));
        }
    }
    for note in notes {
        out.push(' ');
        out.push_str(note);
    }
    out
}

/// Mutable state of one run. Owning the [`LaunchedProcess`] here is what ties
/// the application's lifetime to the run: when the session goes away - by
/// return or by unwinding - the Job Object closes and the process tree dies.
struct Session<'a> {
    scenario: &'a TestScenario,
    dir: PathBuf,
    cancel: CancelFlag,
    run_deadline: Instant,
    started_at: DateTime<Utc>,
    process: Option<LaunchedProcess>,
    window: Option<WindowHandle>,
    /// A `WaitForExit` step passed, so the exit code is not a crash.
    exit_expected: bool,
    evidence: Vec<EvidenceFile>,
    measurements: Vec<Measurement>,
    /// Problems during teardown that belong in the summary.
    notes: Vec<String>,
}

fn safe_file_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "unnamed".into()
    } else {
        trimmed.chars().take(60).collect()
    }
}

fn quoted(element: Option<&UiElement>) -> String {
    match element {
        Some(e) => format!("{:?}", e.display_text()),
        None => "no such element".into(),
    }
}

impl Session<'_> {
    fn run_steps(&mut self) -> (Vec<StepResult>, bool) {
        let scenario = self.scenario;
        let mut results = Vec::with_capacity(scenario.steps.len());
        let mut stop_reason: Option<&'static str> = None;
        let mut aborted = false;

        for (index, step) in scenario.steps.iter().enumerate() {
            if stop_reason.is_none() && self.cancel.is_cancelled() {
                aborted = true;
                stop_reason = Some("not executed: the run was aborted");
            }
            if let Some(reason) = stop_reason {
                results.push(self.result(
                    index,
                    step,
                    StepOutcome::Skipped,
                    reason.into(),
                    None,
                    0,
                    vec![],
                ));
                continue;
            }

            let started = Instant::now();
            let budget = step.timeout_ms.unwrap_or(scenario.default_step_timeout_ms)
                + step.action.built_in_duration_ms();
            let deadline = Deadline::new(Duration::from_millis(budget), &self.cancel)
                .capped(self.run_deadline);
            let outcome = if Instant::now() >= self.run_deadline {
                Err(WinTestError::Timeout {
                    what: "the whole run (overall timeout)".into(),
                    waited_ms: scenario.overall_timeout_ms,
                })
            } else {
                self.step(index, step, &deadline)
            };
            let duration_ms = started.elapsed().as_millis() as u64;

            match outcome {
                Ok(actual) => {
                    results.push(self.result(
                        index,
                        step,
                        StepOutcome::Passed,
                        actual,
                        None,
                        duration_ms,
                        self.evidence_of(index),
                    ));
                }
                Err(WinTestError::Cancelled) => {
                    aborted = true;
                    stop_reason = Some("not executed: the run was aborted");
                    results.push(self.result(
                        index,
                        step,
                        StepOutcome::Skipped,
                        "interrupted by the emergency stop".into(),
                        None,
                        duration_ms,
                        vec![],
                    ));
                }
                Err(error) => {
                    let outcome = if error.is_application_failure() {
                        StepOutcome::Failed
                    } else {
                        StepOutcome::Error
                    };
                    let actual = self.describe_failure(index, &error);
                    let evidence = self.evidence_of(index);
                    results.push(self.result(
                        index,
                        step,
                        outcome,
                        actual,
                        Some(error.to_string()),
                        duration_ms,
                        evidence,
                    ));
                    if !step.continue_on_failure {
                        stop_reason = Some("not executed: an earlier step failed");
                    }
                }
            }
        }
        (results, aborted)
    }

    #[allow(clippy::too_many_arguments)]
    fn result(
        &self,
        index: usize,
        step: &TestStep,
        outcome: StepOutcome,
        actual: String,
        error: Option<String>,
        duration_ms: u64,
        evidence: Vec<EvidenceId>,
    ) -> StepResult {
        StepResult {
            index,
            name: step.name.clone(),
            action: step.action.clone(),
            expected: step.expectation(),
            actual,
            outcome,
            duration_ms,
            error,
            evidence,
        }
    }

    /// Ids of every evidence file attached while executing step `index`.
    fn evidence_of(&self, index: usize) -> Vec<EvidenceId> {
        self.evidence
            .iter()
            .filter(|e| e.step_index == Some(index))
            .map(|e| e.id)
            .collect()
    }

    /// What was actually observed when a step failed. Also attaches an
    /// automatic screenshot of the window as it looked at that moment.
    fn describe_failure(&mut self, index: usize, error: &WinTestError) -> String {
        let mut actual = match error {
            WinTestError::Assertion { actual, .. } => actual.clone(),
            other => other.to_string(),
        };
        let exited = match self.process.as_ref().map(LaunchedProcess::try_exit) {
            Some(Ok(Some(exit))) => {
                actual.push_str(&format!(
                    "; the application is no longer running (exit code {:#x})",
                    exit.code
                ));
                true
            }
            _ => false,
        };
        if let (Some(window), false) = (self.window, exited)
            && let Err(e) = self.screenshot(index, "failure", window)
        {
            actual.push_str(&format!("; no failure screenshot could be taken: {e}"));
        }
        actual
    }

    fn attach(
        &mut self,
        kind: EvidenceKind,
        label: String,
        path: &Path,
        step: Option<usize>,
    ) -> Result<EvidenceId> {
        let file = EvidenceFile::from_path(kind, label, path, step)?;
        let id = file.id;
        self.evidence.push(file);
        Ok(id)
    }

    fn screenshot(
        &mut self,
        index: usize,
        name: &str,
        window: WindowHandle,
    ) -> Result<capture::SavedImage> {
        let image = capture::capture_window(window)?;
        let path = self
            .dir
            .join(format!("{:02}-{}.png", index + 1, safe_file_name(name)));
        let saved = image.save_png(&path)?;
        self.attach(
            EvidenceKind::Screenshot,
            name.to_string(),
            &path,
            Some(index),
        )?;
        Ok(saved)
    }

    fn process(&self) -> Result<&LaunchedProcess> {
        self.process
            .as_ref()
            .ok_or_else(|| WinTestError::Invalid("the application has not been launched".into()))
    }

    /// Fail fast with a clear error if the application has died.
    fn ensure_running(&self) -> Result<()> {
        match self.process()?.try_exit()? {
            Some(exit) => Err(WinTestError::ProcessExited { code: exit.code }),
            None => Ok(()),
        }
    }

    /// The window UI steps act on: the one chosen by `WaitForWindow`, else the
    /// application's main window (waited for).
    fn target_window(&mut self, deadline: &Deadline) -> Result<WindowHandle> {
        if let Some(w) = self.window {
            return Ok(w);
        }
        let info = self.process()?.wait_for_main_window_until(deadline)?;
        self.window = Some(info.handle);
        Ok(info.handle)
    }

    /// Run a UI Automation call; if it fails because the application died,
    /// report that instead of the secondary UIA error.
    fn ui<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        match call() {
            Ok(v) => Ok(v),
            Err(e) => {
                self.ensure_running()?;
                Err(e)
            }
        }
    }

    /// Poll until the first element matching `selector` satisfies `accept`.
    /// On timeout the error says what was there instead.
    fn expect_element(
        &mut self,
        selector: &Selector,
        deadline: &Deadline,
        expected: String,
        accept: impl Fn(Option<&UiElement>) -> bool,
        describe: impl Fn(Option<&UiElement>) -> String,
    ) -> Result<Option<UiElement>> {
        let window = self.target_window(deadline)?;
        let mut last = "nothing was observed".to_string();
        let polled = deadline.poll(&expected, Duration::from_millis(100), || {
            let found = self
                .ui(|| uia::find_all(window, selector))?
                .into_iter()
                .next();
            if accept(found.as_ref()) {
                return Ok(Some(found));
            }
            last = describe(found.as_ref());
            Ok(None)
        });
        match polled {
            Err(WinTestError::Timeout { .. }) => Err(WinTestError::Assertion {
                expected,
                actual: last,
            }),
            other => other,
        }
    }

    /// Wait for the element, then act on it through a UIA pattern.
    fn act(
        &mut self,
        selector: &Selector,
        deadline: &Deadline,
        action: impl FnOnce(WindowHandle, &Selector) -> Result<Acted>,
    ) -> Result<Acted> {
        let window = self.target_window(deadline)?;
        self.ui(|| uia::wait_for_element_until(window, selector, deadline))?;
        self.ui(|| action(window, selector))
    }

    fn log_query(&self, globs: &[String], last_lines: Option<usize>) -> LogQuery {
        let globs = if globs.is_empty() {
            self.scenario.log_globs.clone()
        } else {
            globs.to_vec()
        };
        let mut query = LogQuery::new(globs).since(self.started_at);
        query.last_lines = last_lines;
        query
    }

    /// Copy collected logs into the evidence directory and attach them.
    fn attach_logs(
        &mut self,
        logs: &[CollectedLog],
        prefix: &str,
        step: Option<usize>,
    ) -> Result<()> {
        for (n, log) in logs.iter().enumerate() {
            let original = log
                .path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| "log".into());
            let path = self
                .dir
                .join("logs")
                .join(format!("{prefix}-{n}-{}", safe_file_name(&original)));
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| WinTestError::io(parent.display(), e))?;
            }
            std::fs::write(&path, log.text()).map_err(|e| WinTestError::io(path.display(), e))?;
            self.attach(
                EvidenceKind::Log,
                log.path.display().to_string(),
                &path,
                step,
            )?;
        }
        Ok(())
    }

    fn step(&mut self, index: usize, step: &TestStep, deadline: &Deadline) -> Result<String> {
        match &step.action {
            StepAction::Launch => {
                let process = LaunchedProcess::launch(&self.scenario.application)?;
                let pid = process.pid();
                self.process = Some(process);
                Ok(format!("process {pid} started"))
            }
            StepAction::WaitForWindow {
                title_contains,
                class_name,
            } => {
                let info = if title_contains.is_none() && class_name.is_none() {
                    self.process()?.wait_for_main_window_until(deadline)?
                } else {
                    let query = WindowQuery {
                        pid: Some(self.process()?.pid()),
                        title_contains: title_contains.clone(),
                        class_name: class_name.clone(),
                        ..WindowQuery::default()
                    };
                    match window::wait_for_until(&query, deadline) {
                        Ok(info) => info,
                        Err(e) => {
                            self.ensure_running()?;
                            return Err(e);
                        }
                    }
                };
                self.window = Some(info.handle);
                Ok(format!(
                    "window {:?} ({}x{}) appeared",
                    info.title,
                    info.bounds.width(),
                    info.bounds.height()
                ))
            }
            StepAction::FindElement { selector } | StepAction::AssertExists { selector } => {
                let found = self.expect_element(
                    selector,
                    deadline,
                    format!("element {selector} to exist"),
                    |e| e.is_some(),
                    |_| "no such element".into(),
                )?;
                Ok(format!(
                    "found {}",
                    found.map(|e| e.describe()).unwrap_or_default()
                ))
            }
            StepAction::Invoke { selector } => {
                let done = self.act(selector, deadline, uia::invoke)?;
                Ok(format!(
                    "invoked {} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::SetValue { selector, value } => {
                let done = self.act(selector, deadline, |w, s| uia::set_value(w, s, value))?;
                Ok(format!(
                    "set {} to {value:?} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::Toggle { selector } => {
                let done = self.act(selector, deadline, uia::toggle)?;
                Ok(format!(
                    "toggled {} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::SetChecked { selector, checked } => {
                let window = self.target_window(deadline)?;
                let found = self.ui(|| uia::wait_for_element_until(window, selector, deadline))?;
                let state = if *checked { "checked" } else { "unchecked" };
                Ok(
                    match self.ui(|| uia::set_checked(window, selector, *checked))? {
                        Some(done) => format!(
                            "{} toggled to {state} via {}",
                            done.element.describe(),
                            done.via
                        ),
                        None => format!("{} was already {state}", found.describe()),
                    },
                )
            }
            StepAction::Select { selector } => {
                let done = self.act(selector, deadline, uia::select)?;
                Ok(format!(
                    "selected {} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::Expand { selector } => {
                let done = self.act(selector, deadline, uia::expand)?;
                Ok(format!(
                    "expanded {} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::Collapse { selector } => {
                let done = self.act(selector, deadline, uia::collapse)?;
                Ok(format!(
                    "collapsed {} via {}",
                    done.element.describe(),
                    done.via
                ))
            }
            StepAction::AssertTextEquals { selector, text } => {
                let found = self.expect_element(
                    selector,
                    deadline,
                    format!("element {selector} to show {text:?}"),
                    |e| e.is_some_and(|e| e.display_text() == text),
                    quoted,
                )?;
                Ok(quoted(found.as_ref()))
            }
            StepAction::AssertTextContains { selector, text } => {
                let found = self.expect_element(
                    selector,
                    deadline,
                    format!("element {selector} to show text containing {text:?}"),
                    |e| e.is_some_and(|e| e.display_text().contains(text.as_str())),
                    quoted,
                )?;
                Ok(quoted(found.as_ref()))
            }
            StepAction::AssertEnabled { selector, enabled } => {
                let state = |e: Option<&UiElement>| match e {
                    Some(e) if e.enabled => "enabled".to_string(),
                    Some(_) => "disabled".to_string(),
                    None => "no such element".to_string(),
                };
                let found = self.expect_element(
                    selector,
                    deadline,
                    format!(
                        "element {selector} to be {}",
                        if *enabled { "enabled" } else { "disabled" }
                    ),
                    |e| e.is_some_and(|e| e.enabled == *enabled),
                    state,
                )?;
                Ok(state(found.as_ref()))
            }
            StepAction::Screenshot { label } => {
                self.ensure_running()?;
                let window = self.target_window(deadline)?;
                let saved = self.screenshot(index, label, window)?;
                Ok(format!(
                    "captured {}x{} PNG ({} bytes)",
                    saved.width, saved.height, saved.size_bytes
                ))
            }
            StepAction::Wait { ms } => {
                deadline.sleep(Duration::from_millis(*ms))?;
                Ok(format!("waited {ms} ms"))
            }
            StepAction::CollectLogs { globs, last_lines } => {
                let logs = logs::collect(&self.log_query(globs, *last_lines))?;
                let lines: usize = logs.iter().map(|l| l.lines.len()).sum();
                self.attach_logs(&logs, &format!("{:02}", index + 1), Some(index))?;
                Ok(format!(
                    "collected {} log file(s), {lines} line(s)",
                    logs.len()
                ))
            }
            StepAction::AssertNoErrorsInLogs { globs, patterns } => {
                let scanner =
                    ErrorScanner::new(patterns.as_ref().unwrap_or(&ErrorPatterns::default()))?;
                let logs = logs::collect(&self.log_query(globs, None))?;
                let findings = scanner.scan(&logs);
                if findings.is_empty() {
                    let lines: usize = logs.iter().map(|l| l.lines.len()).sum();
                    return Ok(format!(
                        "no error lines in {} log file(s), {lines} line(s)",
                        logs.len()
                    ));
                }
                // Keep the offending logs with the run before reporting.
                self.attach_logs(&logs, &format!("{:02}-errors", index + 1), Some(index))?;
                let shown: Vec<String> = findings
                    .iter()
                    .take(3)
                    .map(|f| format!("{:?}", f.text))
                    .collect();
                Err(WinTestError::Assertion {
                    expected: "no error lines in the logs".into(),
                    actual: format!(
                        "{} error line(s), e.g. {}",
                        findings.len(),
                        shown.join(", ")
                    ),
                })
            }
            StepAction::Measure {
                duration_ms,
                interval_ms,
                frame_time_log,
            } => {
                let pid = self.process()?.pid();
                self.ensure_running()?;
                let sampler = ResourceSampler::start(pid, Duration::from_millis(*interval_ms))?;
                let slept = deadline.sleep(Duration::from_millis(*duration_ms));
                let series = sampler.stop()?;
                slept?;
                if let Some(reason) = &series.ended_early {
                    self.ensure_running()?;
                    return Err(WinTestError::Io(format!(
                        "resource sampling stopped early: {reason}"
                    )));
                }
                let s = &series.summary;
                let mut push = |name: &str, value: Option<f64>, unit: &str| {
                    self.measurements.push(match value {
                        Some(v) => Measurement::measured(name, v, unit).at_step(index),
                        None => {
                            Measurement::not_measured(name, unit, "too few samples").at_step(index)
                        }
                    });
                };
                push(
                    "cpu_percent_avg",
                    s.cpu_percent.map(|c| c.avg),
                    "% of machine",
                );
                push(
                    "cpu_percent_max",
                    s.cpu_percent.map(|c| c.max),
                    "% of machine",
                );
                push(
                    "working_set_max",
                    s.working_set_bytes.map(|c| c.max),
                    "bytes",
                );
                push("private_bytes_max", s.private_bytes.map(|c| c.max), "bytes");
                push("handle_count_max", s.handle_count.map(|c| c.max), "handles");
                push("thread_count_max", s.thread_count.map(|c| c.max), "threads");
                let fps = match frame_time_log {
                    Some(path) => FrameTimeLog::new(path).read()?,
                    None => NoFpsSource.read()?,
                };
                let fps_text = match fps {
                    FpsReading::Measured(stats) => {
                        self.measurements.extend([
                            Measurement::measured("fps_average", stats.average_fps, "fps")
                                .at_step(index),
                            Measurement::measured(
                                "fps_one_percent_low",
                                stats.one_percent_low_fps,
                                "fps",
                            )
                            .at_step(index),
                            Measurement::measured(
                                "frame_time_worst",
                                stats.worst_frame_time_ms,
                                "ms",
                            )
                            .at_step(index),
                        ]);
                        format!(
                            "{:.1} fps average over {} frames ({})",
                            stats.average_fps, stats.frames, stats.source
                        )
                    }
                    FpsReading::NotMeasured { reason } => {
                        self.measurements.push(
                            Measurement::not_measured("fps_average", "fps", &reason).at_step(index),
                        );
                        format!("frame rate not measured ({reason})")
                    }
                };
                Ok(format!(
                    "{} samples over {} ms: CPU avg {}, peak working set {}; {fps_text}",
                    s.sample_count,
                    s.duration_ms,
                    s.cpu_percent
                        .map_or("not measured".into(), |c| format!("{:.1} %", c.avg)),
                    s.working_set_bytes
                        .map_or("not measured".into(), |w| format!(
                            "{:.1} MiB",
                            w.max / 1_048_576.0
                        )),
                ))
            }
            StepAction::WaitForExit { expect_code } => {
                let process = self.process()?;
                let exit =
                    deadline.poll("the application to exit", Duration::from_millis(25), || {
                        process.try_exit()
                    })?;
                if let Some(want) = expect_code
                    && exit.code != *want
                {
                    return Err(WinTestError::Assertion {
                        expected: format!("exit code {want:#x}"),
                        actual: format!("exit code {:#x}", exit.code),
                    });
                }
                self.exit_expected = true;
                Ok(format!("exited with code {:#x}", exit.code))
            }
            StepAction::Close { grace_ms } => {
                let exit = self
                    .process()?
                    .close_gracefully_until(Duration::from_millis(*grace_ms), &self.cancel)?;
                self.window = None;
                Ok(
                    if exit.terminated_by_harness
                        && exit.code == crate::process::HARNESS_KILL_EXIT_CODE
                    {
                        format!("did not close within {grace_ms} ms and was terminated")
                    } else {
                        format!("closed with exit code {:#x}", exit.code)
                    },
                )
            }
        }
    }

    /// Always runs: collect the scenario's logs and captured output, then end
    /// the process tree. Problems here are recorded as notes rather than
    /// lost, and never prevent the teardown that follows them.
    fn finish(&mut self) -> Option<ExitInfo> {
        if !self.scenario.log_globs.is_empty() {
            let collected = logs::collect(&self.log_query(&[], None))
                .and_then(|logs| self.attach_logs(&logs, "final", None));
            if let Err(e) = collected {
                self.notes
                    .push(format!("The final log collection failed: {e}."));
            }
        }
        let process = self.process.take()?;
        let exit = match process.kill() {
            Ok(exit) => Some(exit),
            Err(e) => {
                // Dropping `process` below still closes the job, which kills the tree.
                self.notes.push(format!(
                    "The application could not be terminated cleanly: {e}."
                ));
                None
            }
        };
        for (name, text) in [("stdout", process.stdout()), ("stderr", process.stderr())] {
            if text.is_empty() {
                continue;
            }
            let path = self.dir.join(format!("{name}.txt"));
            let attached = std::fs::write(&path, &text)
                .map_err(|e| WinTestError::io(path.display(), e))
                .and_then(|()| {
                    self.attach(EvidenceKind::Output, name.to_string(), &path, None)
                        .map(|_| ())
                });
            if let Err(e) = attached {
                self.notes
                    .push(format!("The application's {name} could not be saved: {e}."));
            }
        }
        exit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::test_support::step;

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(safe_file_name("after copy: 100%"), "after_copy__100");
        assert_eq!(safe_file_name("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(safe_file_name("///"), "unnamed");
        assert_eq!(safe_file_name(&"x".repeat(200)).len(), 60);
    }

    #[test]
    fn summaries_name_the_failing_step_and_the_exit() {
        let steps = vec![
            step(0, StepOutcome::Passed),
            step(1, StepOutcome::Failed),
            step(2, StepOutcome::Skipped),
        ];
        let s = summarise(
            RunStatus::Failed,
            &steps,
            Some(&ExitInfo::classify(3, false)),
            true,
            &[],
        );
        assert!(
            s.starts_with("Step 2 of 3 (step 1) failed: expected x, but found y"),
            "{s}"
        );
        assert!(s.contains("crashed (exit code 0x3)"), "{s}");
        let ok = summarise(
            RunStatus::Passed,
            &steps[..1],
            Some(&ExitInfo::classify(0xAA_1001, true)),
            false,
            &["Note.".into()],
        );
        assert_eq!(
            ok,
            "All 1 steps passed. The application was closed by the test harness. Note."
        );
        assert!(
            summarise(RunStatus::Aborted, &steps, None, false, &[])
                .starts_with("Aborted by emergency stop after 1 of 3")
        );
    }

    #[test]
    fn an_invalid_scenario_is_rejected_before_anything_is_launched() {
        let dir = tempfile::tempdir().unwrap();
        let empty = TestScenario::new("nothing", crate::process::LaunchSpec::new("x.exe"));
        let err = execute(
            &empty,
            &RunContext::default(),
            dir.path(),
            &CancelFlag::new(),
        )
        .unwrap_err();
        assert!(matches!(err, WinTestError::Invalid(_)));
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "no evidence directory for a run that never started"
        );
    }
}
