//! Work execution: tasks being worked on by employees, in the background.
//!
//! One background worker per task at a time. `start_task_work` returns as soon
//! as the worker is registered; everything that happens afterwards arrives as
//! bus events, and a failure to drive the work is recorded (in memory and in
//! the event log), never dropped.
//!
//! The same module owns the human side of tool approvals: the owner approves or
//! rejects a held call here, the approved call runs exactly once, and the
//! employee's run is told the outcome and continued.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_gateway::{ChatResponse, ContentPart, Message, MockProvider, MockStep, ProviderKind, Role, StopReason, Usage};
use aai_security::{ApproverRequirement, HeldAction, Verdict};
use aai_runtime::{AgentStatus, Run, RunControl, ToolEffect, ToolExecutor, ToolOutput};
use aai_tasks::{Actor, ColumnKey, Evidence, EvidenceKind, MoveOutcome, ProposedAssignment, Task, TaskPatch, TaskStatus, Transition};
use aai_tools::{ApprovalId, ApprovalRequest, ToolContext, ToolRegistry, ToolResult, ToolStatus, Workspace};
use aai_workforce::permissions_for;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// A task that has a background worker right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActiveWork {
    pub task_id: TaskId,
    pub task_title: String,
    pub company_id: CompanyId,
    pub employee_id: Option<EmployeeId>,
    pub started_at: DateTime<Utc>,
    /// The owner asked for this work to stop; it pauses after the step in flight.
    pub stop_requested: bool,
}

/// Why the last attempt to drive a task's work ended in an error.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkError {
    pub task_id: TaskId,
    pub at: DateTime<Utc>,
    /// `CoreError::code()`.
    pub code: String,
    pub message: String,
}

/// What `recover_interrupted_work` found and did at startup.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RecoveryReport {
    /// Runs that were mid-execution when the application last stopped.
    pub interrupted: Vec<RecoveredRun>,
    /// Task status corrections made by re-evaluating dependencies.
    pub readiness_changes: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecoveredRun {
    pub run_id: RunId,
    pub task_id: Option<TaskId>,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub objective: String,
    /// The run was started again.
    pub resumed: bool,
    /// Why it was not resumed, when it was not.
    pub not_resumed_reason: Option<String>,
}

/// One run that `resume_waiting` looked at.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResumeAttempt {
    pub run_id: RunId,
    pub task_id: Option<TaskId>,
    pub started: bool,
    pub error: Option<String>,
}

/// The result of an owner decision on a held tool call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ApprovalOutcome {
    pub request: ApprovalRequest,
    /// The single execution of an approved call. `None` for a rejection.
    pub result: Option<ToolResult>,
    /// The employee's run was told the outcome and is continuing (or will, when its current activation ends).
    pub resumed: bool,
    /// Why the run was not continued, when it was not.
    pub not_resumed_reason: Option<String>,
}

/// The owner's verdict on one acceptance criterion.
#[derive(Debug, Clone, Deserialize)]
pub struct CriterionVerdict {
    pub index: usize,
    /// What the owner checked. Stored as the evidence description.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Default)]
struct Inner {
    running: HashMap<TaskId, ActiveWork>,
    /// Runs the owner asked to stop; cleared when the activation ends.
    stops: HashSet<RunId>,
    /// Runs holding a tool call the owner has not decided yet. They stay
    /// paused: the employee does not carry on as if the action had been refused.
    awaiting: HashSet<RunId>,
    /// Messages for a run, delivered to its transcript before its next activation.
    notes: HashMap<RunId, Vec<String>>,
    errors: HashMap<TaskId, WorkError>,
    recovery: Option<RecoveryReport>,
    /// Account state at the last automatic retry of waiting runs.
    last_resource_fingerprint: Option<String>,
}

/// Shared, in-memory state of the work layer. Never held across an await.
#[derive(Clone, Default)]
pub(crate) struct WorkState {
    inner: Arc<Mutex<Inner>>,
    mock: Arc<Mutex<Option<MockProvider>>>,
}

impl WorkState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The maps hold no invariant a panicking holder could break.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The engine's pause switch: the global emergency stop, or an owner's stop of this run.
    pub(crate) fn control(&self, emergency_stop: Arc<AtomicBool>) -> Arc<dyn RunControl> {
        let state = self.clone();
        Arc::new(move |run: &Run| -> Option<String> {
            if emergency_stop.load(Ordering::SeqCst) {
                return Some("emergency stop is engaged".to_string());
            }
            let inner = state.lock();
            if inner.stops.contains(&run.id) {
                return Some("stopped by the owner".to_string());
            }
            inner.awaiting.contains(&run.id).then(|| AWAITING_APPROVAL.to_string())
        })
    }
}

/// Why a run is paused while one of its tool calls waits for the owner.
pub const AWAITING_APPROVAL: &str = "waiting for your approval of an action";

/// The engine's tool layer with one addition: when a call ends up held for
/// approval, the run is marked so the engine pauses it before the next step
/// instead of asking the model to continue without the answer.
pub(crate) struct ApprovalGate {
    inner: Arc<dyn ToolExecutor>,
    registry: Arc<ToolRegistry>,
    state: WorkState,
}

impl ApprovalGate {
    pub(crate) fn new(inner: Arc<dyn ToolExecutor>, registry: Arc<ToolRegistry>, state: WorkState) -> Self {
        Self { inner, registry, state }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for ApprovalGate {
    fn specs(&self, run: &Run) -> Vec<aai_gateway::ToolSpec> {
        self.inner.specs(run)
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        self.inner.effect(tool)
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        let output = self.inner.execute(run, tool, arguments).await;
        if has_pending_approval(&self.registry, run).await {
            self.state.lock().awaiting.insert(run.id);
        }
        output
    }
}

/// Whether the run has a tool call the owner has not decided. A storage
/// failure counts as "no": it must not freeze a run that is not waiting.
async fn has_pending_approval(registry: &ToolRegistry, run: &Run) -> bool {
    match registry.approvals().list_pending(run.company_id).await {
        Ok(pending) => pending.iter().any(|a| a.run_id == run.id),
        Err(e) => {
            tracing::warn!(run = %run.id, error = %e, "could not check for pending approvals");
            false
        }
    }
}

/// Removes the task from the running set when its worker ends, however it ends.
struct WorkerGuard {
    state: WorkState,
    task: TaskId,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.state.lock().running.remove(&self.task);
    }
}

/// Parse a scripted mock conversation (development and automated checks only).
///
/// A JSON array of steps: `{"text": "..."}` is a final answer,
/// `{"tool": "fs_write", "arguments": {...}}` is a tool call.
pub fn mock_script_from_json(json_text: &str) -> CoreResult<Vec<MockStep>> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Step {
        Text { text: String },
        Tool { tool: String, #[serde(default)] arguments: serde_json::Value },
    }
    let steps: Vec<Step> = serde_json::from_str(json_text).map_err(|e| CoreError::Invalid(format!("mock script is not valid: {e}")))?;
    Ok(steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| match s {
            Step::Text { text } => MockStep::Text(text),
            Step::Tool { tool, arguments } => MockStep::Respond(ChatResponse {
                model: String::new(),
                message: Message { role: Role::Assistant, content: vec![ContentPart::ToolCall { id: format!("script-{i}"), name: tool, arguments }] },
                stop_reason: StopReason::ToolUse,
                usage: Usage { input_tokens: Some(1), output_tokens: Some(1) },
            }),
        })
        .collect())
}

impl AppCore {
    // ---- starting and stopping -----------------------------------------

    /// Start (or continue) work on an assigned task in the background.
    ///
    /// Returns once the worker is registered. Refused while the emergency stop
    /// is engaged, when the task already has a worker, when its assignee is
    /// already working on something else, and when the company is at its
    /// concurrent-work limit.
    pub async fn start_task_work(&self, task_id: TaskId) -> CoreResult<ActiveWork> {
        self.ensure_running()?;
        let task = self.tasks.get_task(task_id).await?;
        if task.status.is_terminal() {
            return Err(CoreError::Conflict(format!("task \"{}\" is already {}", task.title, task.status)));
        }
        let Some(assignee) = task.assignee else {
            return Err(CoreError::Invalid(format!("task \"{}\" has no assignee; assign it before starting work", task.title)));
        };
        let limit = self.org.get_company(task.company).await?.policy.max_concurrent_working as usize;
        self.apply_scripted_mock().await;

        let work = ActiveWork {
            task_id,
            task_title: task.title.clone(),
            company_id: task.company,
            employee_id: Some(assignee),
            started_at: aai_core::now(),
            stop_requested: false,
        };
        {
            let mut inner = self.work.lock();
            if inner.running.contains_key(&task_id) {
                return Err(CoreError::Conflict(format!("task \"{}\" is already being worked on", task.title)));
            }
            if let Some(other) = inner.running.values().find(|w| w.employee_id == Some(assignee)) {
                return Err(CoreError::Conflict(format!(
                    "the assignee is already working on \"{}\"; an employee works on one task at a time",
                    other.task_title
                )));
            }
            let in_company = inner.running.values().filter(|w| w.company_id == task.company).count();
            if in_company >= limit {
                return Err(CoreError::Conflict(format!(
                    "the company's policy allows {limit} employee(s) working at once and {in_company} already are"
                )));
            }
            inner.errors.remove(&task_id);
            inner.running.insert(task_id, work.clone());
        }
        let core = self.clone();
        tokio::spawn(async move { core.drive(task_id).await });
        Ok(work)
    }

    /// The worker: drive the task's run until it settles, delivering any
    /// messages queued for it (approval outcomes) between activations.
    async fn drive(&self, task_id: TaskId) {
        let _guard = WorkerGuard { state: self.work.clone(), task: task_id };
        let ended = loop {
            if let Err(e) = self.deliver_notes(task_id).await {
                break Err(e);
            }
            match self.dispatcher.work_on(task_id).await {
                Err(e) => break Err(e),
                Ok(outcome) => {
                    let run = &outcome.run;
                    let again = {
                        let mut inner = self.work.lock();
                        let stop_requested = inner.stops.remove(&run.id);
                        let has_notes = inner.notes.get(&run.id).is_some_and(|n| !n.is_empty());
                        if run.status.is_terminal() {
                            inner.notes.remove(&run.id);
                            inner.awaiting.remove(&run.id);
                        }
                        let again = has_notes && !run.status.is_terminal() && !stop_requested && !self.is_stopped();
                        if !again {
                            // Deregister under the same lock that queues notes, so a
                            // decision made now starts a new worker instead of being lost.
                            inner.running.remove(&task_id);
                        }
                        again
                    };
                    if !again {
                        break Ok(outcome);
                    }
                }
            }
        };
        self.work.lock().running.remove(&task_id);
        match ended {
            Ok(outcome) => {
                self.record_model_outcome(&outcome.task, &outcome.run).await;
                self.bus.publish(Event::new(
                    EventKind::TaskUpdated,
                    format!("Work on \"{}\" ended: task is {}", outcome.task.title, outcome.task.status),
                    json!({
                        "task_id": task_id, "company_id": outcome.task.company, "run_id": outcome.run.id,
                        "employee_id": outcome.run.employee_id, "change": "work_ended",
                        "task_status": outcome.task.status, "run_status": outcome.run.status,
                    }),
                ));
            }
            Err(e) => {
                tracing::error!(task = %task_id, error = %e, "work on a task could not be driven");
                let error = WorkError { task_id, at: aai_core::now(), code: e.code().to_string(), message: e.to_string() };
                let open = self.dispatcher.open_run(task_id).await.ok().flatten().map(|r| r.id);
                {
                    let mut inner = self.work.lock();
                    if let Some(run) = open {
                        inner.stops.remove(&run);
                    }
                    inner.errors.insert(task_id, error);
                }
                let company = self.tasks.get_task(task_id).await.ok().map(|t| t.company);
                self.bus.publish(Event::new(
                    EventKind::AgentFailed,
                    format!("Work could not continue: {e}"),
                    json!({"task_id": task_id, "company_id": company, "reason": e.to_string(), "code": e.code(), "stage": "dispatch"}),
                ));
            }
        }
    }

    /// Append queued messages to the transcript of the task's unfinished run.
    async fn deliver_notes(&self, task_id: TaskId) -> CoreResult<()> {
        let Some(run) = self.dispatcher.open_run(task_id).await? else { return Ok(()) };
        let notes = self.work.lock().notes.remove(&run.id).unwrap_or_default();
        for note in notes {
            self.engine.store().append_message(run.id, &Message::user(note)).await?;
        }
        Ok(())
    }

    /// Tell the router how the model's work on this task turned out.
    async fn record_model_outcome(&self, task: &Task, run: &Run) {
        let verified = match task.status {
            TaskStatus::Completed => true,
            TaskStatus::Failed => false,
            _ => return,
        };
        self.record_task_outcome(task, run, verified).await;
    }

    async fn record_task_outcome(&self, task: &Task, run: &Run, verified: bool) {
        let Some(model) = &run.state.current_model else { return };
        let kind = task.spec.kind.clone().unwrap_or_else(|| "general".to_string());
        let model = aai_router::ModelRef::new(model.account_id, model.model_id.clone());
        if let Err(e) = self.router.record_task_outcome(&model, &kind, verified).await {
            tracing::warn!(task = %task.id, error = %e, "could not record the task outcome for the model");
        }
    }

    /// Ask a run that is executing to stop. It pauses after the step in flight;
    /// the task then waits and can be started again later.
    pub async fn stop_run(&self, run_id: RunId) -> CoreResult<()> {
        let run = self.engine.store().get(run_id).await?;
        let Some(task) = run.task_id else {
            return Err(CoreError::Conflict("this run is not attached to a task and is not executing".into()));
        };
        let mut inner = self.work.lock();
        match inner.running.get_mut(&task) {
            Some(work) => {
                work.stop_requested = true;
                inner.stops.insert(run_id);
                Ok(())
            }
            None => Err(CoreError::Conflict(format!("{} is not working right now", run.state.identity.name))),
        }
    }

    /// Stop the work on a task (if any is executing) and wait until its worker has ended.
    pub async fn stop_task_work(&self, task_id: TaskId, wait: Duration) -> CoreResult<()> {
        if !self.is_task_running(task_id) {
            return Ok(());
        }
        // The run exists once the worker has started it; until then keep asking.
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if !self.is_task_running(task_id) {
                return Ok(());
            }
            if let Some(run) = self.dispatcher.open_run(task_id).await? {
                let mut inner = self.work.lock();
                if let Some(work) = inner.running.get_mut(&task_id) {
                    work.stop_requested = true;
                    inner.stops.insert(run.id);
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(CoreError::Conflict("the employee has not reached a point where the work can stop yet; try again in a moment".into()));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub fn is_task_running(&self, task_id: TaskId) -> bool {
        self.work.lock().running.contains_key(&task_id)
    }

    /// Tasks with a background worker right now.
    pub fn work_running(&self) -> Vec<ActiveWork> {
        let mut out: Vec<ActiveWork> = self.work.lock().running.values().cloned().collect();
        out.sort_by_key(|w| w.started_at);
        out
    }

    /// The last error recorded for a task's work, until it is started again.
    pub fn work_error(&self, task_id: TaskId) -> Option<WorkError> {
        self.work.lock().errors.get(&task_id).cloned()
    }

    pub fn work_errors(&self) -> Vec<WorkError> {
        let mut out: Vec<WorkError> = self.work.lock().errors.values().cloned().collect();
        out.sort_by_key(|e| e.at);
        out
    }

    /// Dismiss a recorded work error.
    pub fn clear_work_error(&self, task_id: TaskId) {
        self.work.lock().errors.remove(&task_id);
    }

    /// Wait until no task has a worker (tests and orderly shutdown).
    pub async fn wait_for_idle(&self, wait: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + wait;
        while !self.work.lock().running.is_empty() {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }

    // ---- resuming ------------------------------------------------------

    /// Try again every run that is waiting for a model.
    pub async fn resume_waiting(&self) -> CoreResult<Vec<ResumeAttempt>> {
        self.ensure_running()?;
        let mut out = Vec::new();
        for run in self.engine.waiting_for_resources().await? {
            let attempt = match run.task_id {
                None => ResumeAttempt { run_id: run.id, task_id: None, started: false, error: Some("the run is not attached to a task".into()) },
                Some(task) => match self.start_task_work(task).await {
                    Ok(_) => ResumeAttempt { run_id: run.id, task_id: Some(task), started: true, error: None },
                    Err(e) => ResumeAttempt { run_id: run.id, task_id: Some(task), started: false, error: Some(e.to_string()) },
                },
            };
            out.push(attempt);
        }
        Ok(out)
    }

    /// Retry waiting runs when the accounts look different from the last
    /// automatic attempt (a cooldown ended, an account was added or repaired).
    /// Returns the attempts made, if any were.
    pub async fn resume_waiting_if_resources_changed(&self) -> CoreResult<Vec<ResumeAttempt>> {
        if self.is_stopped() || self.engine.waiting_for_resources().await?.is_empty() {
            return Ok(Vec::new());
        }
        let now = aai_core::now();
        let mut usable: Vec<String> = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .filter(|a| a.enabled && a.health.unavailable_until.is_none_or(|until| until <= now))
            .map(|a| format!("{}:{:?}", a.id, a.health.status))
            .collect();
        usable.sort();
        let fingerprint = usable.join(",");
        {
            let mut inner = self.work.lock();
            if usable.is_empty() || inner.last_resource_fingerprint.as_deref() == Some(fingerprint.as_str()) {
                return Ok(Vec::new());
            }
            inner.last_resource_fingerprint = Some(fingerprint);
        }
        self.resume_waiting().await
    }

    /// Check on a timer whether waiting runs can continue. The interval only
    /// bounds how long after a cooldown ends work picks up again.
    pub fn spawn_resource_watch(&self, every: Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                match core.resume_waiting_if_resources_changed().await {
                    Ok(attempts) if !attempts.is_empty() => tracing::info!(count = attempts.len(), "retried runs that were waiting for a model"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "could not check runs waiting for a model"),
                }
            }
        });
    }

    /// Call once at startup. Reconciles runs that were mid-execution when the
    /// application last stopped, heals task readiness, and continues the
    /// interrupted runs unless the emergency stop is engaged.
    pub async fn recover_interrupted_work(&self) -> CoreResult<RecoveryReport> {
        let mut report = RecoveryReport::default();
        for company in self.org.list_companies().await? {
            report.readiness_changes += self.tasks.refresh_readiness(company.id).await?.len();
        }
        // Calls held for approval before the restart still hold their runs.
        let held: Vec<RunId> = self.tools.approvals().list_pending(None).await?.into_iter().map(|a| a.run_id).collect();
        self.work.lock().awaiting.extend(held);
        for run in self.engine.recover_interrupted().await? {
            let (resumed, why) = match run.task_id {
                None => (false, Some("the run is not attached to a task".to_string())),
                Some(_) if self.is_stopped() => (false, Some("emergency stop is engaged".to_string())),
                Some(task) => match self.start_task_work(task).await {
                    Ok(_) => (true, None),
                    Err(e) => (false, Some(e.to_string())),
                },
            };
            report.interrupted.push(RecoveredRun {
                run_id: run.id,
                task_id: run.task_id,
                employee_id: run.employee_id,
                employee_name: run.state.identity.name.clone(),
                objective: run.objective.clone(),
                resumed,
                not_resumed_reason: why,
            });
        }
        self.work.lock().recovery = Some(report.clone());
        Ok(report)
    }

    /// What startup recovery found, if it has run.
    pub fn recovery_report(&self) -> Option<RecoveryReport> {
        self.work.lock().recovery.clone()
    }

    // ---- assignment ----------------------------------------------------

    /// The scheduler's proposals for Ready, unassigned tasks. Nothing is
    /// assigned: the owner accepts a proposal with `assign_and_start` or `assign`.
    pub async fn assignment_proposals(&self, company: CompanyId, limit: usize) -> CoreResult<Vec<ProposedAssignment>> {
        Ok(self.tasks.next_assignments(company, &self.staff, limit).await?)
    }

    /// Assign a task to an employee and start work on it. A task still in
    /// Backlog or Planned is first moved to Ready, which the task engine
    /// refuses while dependencies are incomplete.
    pub async fn assign_and_start(&self, task_id: TaskId, employee: EmployeeId) -> CoreResult<ActiveWork> {
        self.ensure_running()?;
        let tasks = self.owner_tasks();
        let task = tasks.get_task(task_id).await?;
        if matches!(task.status, TaskStatus::Backlog | TaskStatus::Planned) {
            tasks.transition(task_id, Transition::to(TaskStatus::Ready)).await?;
        }
        tasks.assign(task_id, employee).await?;
        self.start_task_work(task_id).await
    }

    // ---- board ---------------------------------------------------------

    /// Move a task to a board column as the owner. A move that would take a
    /// task out from under a working employee is not applied unless
    /// `interrupt` is set, in which case the run is stopped first.
    pub async fn board_move(&self, task_id: TaskId, column: ColumnKey, interrupt: bool) -> CoreResult<MoveOutcome> {
        let first = self.tasks.move_task(task_id, column.clone(), Actor::Owner).await?;
        if !interrupt || !matches!(first, MoveOutcome::RequiresInterrupt { .. }) {
            return Ok(first);
        }
        self.stop_task_work(task_id, Duration::from_secs(60)).await?;
        Ok(self.tasks.confirm_move(task_id, column, Actor::Owner).await?)
    }

    // ---- reviews -------------------------------------------------------

    /// The owner has checked the listed acceptance criteria. Records owner
    /// evidence for each and completes the task; the task engine still refuses
    /// if any criterion is left without passing evidence.
    pub async fn review_complete(&self, task_id: TaskId, verified: Vec<CriterionVerdict>) -> CoreResult<Task> {
        let tasks = self.owner_tasks();
        let task = tasks.get_task(task_id).await?;
        let mut result = task.result.clone().unwrap_or_default();
        for v in &verified {
            if v.index >= task.spec.acceptance_criteria.len() {
                return Err(CoreError::Invalid(format!("the task has no acceptance criterion #{}", v.index + 1)));
            }
            // An earlier owner verdict on the same criterion is replaced, not stacked.
            result.evidence.retain(|e| !(e.criterion_index == Some(v.index) && e.kind == EvidenceKind::Manual && e.verified_by.is_none()));
            result.evidence.push(Evidence {
                criterion_index: Some(v.index),
                kind: EvidenceKind::Manual,
                description: v.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Checked and accepted by the owner").to_string(),
                passed: true,
                verified_by: None,
                reference: None,
            });
        }
        let done = tasks.complete(task_id, result).await?.task;
        if let Some(run) = self.engine.store().list_for_task(task_id).await?.pop() {
            self.record_task_outcome(&done, &run, true).await;
        }
        Ok(done)
    }

    /// Send reviewed work back. The feedback is recorded as the reason for the
    /// status change and appended to the task description, which is what the
    /// next attempt is given. With `restart`, work starts again immediately.
    pub async fn review_send_back(&self, task_id: TaskId, feedback: &str, restart: bool) -> CoreResult<Task> {
        let feedback = feedback.trim();
        if feedback.is_empty() {
            return Err(CoreError::Invalid("say what needs to change before sending the work back".into()));
        }
        let tasks = self.owner_tasks();
        let task = tasks.get_task(task_id).await?;
        if !matches!(task.status, TaskStatus::Reviewing | TaskStatus::Testing) {
            return Err(CoreError::Conflict(format!("task \"{}\" is {} and is not awaiting review", task.title, task.status)));
        }
        let sent = tasks.transition(task_id, Transition::to(TaskStatus::InProgress).with_reason(format!("Sent back by the owner: {feedback}"))).await?.task;
        let mut description = sent.description.trim_end().to_string();
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str(&format!("Review feedback from the owner ({}): {feedback}", aai_core::now().format("%Y-%m-%d %H:%M UTC")));
        let updated = tasks.update_task(task_id, TaskPatch { description: Some(description), ..Default::default() }).await?;
        if let Some(run) = self.engine.store().list_for_task(task_id).await?.pop() {
            self.record_task_outcome(&updated, &run, false).await;
        }
        if restart {
            self.start_task_work(task_id).await?;
        }
        Ok(updated)
    }

    // ---- approvals (human only) ----------------------------------------

    /// Approve a held tool call, run it exactly once, and let the employee
    /// continue with the outcome.
    ///
    /// This is a human decision. `actor` comes from the signed-in session in
    /// the desktop command layer; the security service refuses anything that
    /// is not a human with enough authority for the call's risk, and records
    /// the decision in the audit trail before it is applied. It is never
    /// offered to agents as a tool.
    pub async fn approve_tool_call(&self, actor: &aai_security::Actor, id: ApprovalId, note: Option<String>) -> CoreResult<ApprovalOutcome> {
        // An approval given while stopped could not run; keep it pending instead.
        self.ensure_running()?;
        let (approved, decided_by) = self.decide(actor, id, Verdict::Approve, note.as_deref()).await?;
        let result = match self.approved_context(&approved).await {
            Ok(ctx) => self.tools.invoke_approved(&ctx, id).await,
            Err(e) => {
                // Approved but not runnable (employee gone, workspace missing): say so.
                let request = self.tools.approvals().get(id).await?.unwrap_or(approved);
                self.publish_decision(&request, "approved", &decided_by, Some(&e.to_string()));
                return Err(CoreError::Conflict(format!("the request was approved but could not be run: {e}")));
            }
        };
        let request = self.tools.approvals().get(id).await?.unwrap_or(approved);
        let outcome_text = match result.status {
            ToolStatus::Success => format!("It has now been run. Result:\n{}", result.render_for_model()),
            _ => format!("It could not be run: {}", result.render_for_model()),
        };
        let note_for_run = format!(
            "The owner approved your request to run `{}` ({}). {outcome_text}\nContinue with the task.",
            request.tool, request.summary
        );
        self.publish_decision(&request, "approved", &decided_by, result.error.as_ref().map(|e| e.message.as_str()));
        let (resumed, not_resumed_reason) = self.continue_run_with(&request, note_for_run).await;
        Ok(ApprovalOutcome { request, result: Some(result), resumed, not_resumed_reason })
    }

    /// Reject a held tool call. It can never run. The employee is told and
    /// continues without it. Human only, checked like `approve_tool_call`.
    pub async fn reject_tool_call(&self, actor: &aai_security::Actor, id: ApprovalId, reason: Option<String>) -> CoreResult<ApprovalOutcome> {
        let (request, decided_by) = self.decide(actor, id, Verdict::Deny, reason.as_deref()).await?;
        let why = reason.as_deref().map(str::trim).filter(|r| !r.is_empty()).map(|r| format!(" Reason given: {r}")).unwrap_or_default();
        let note_for_run = format!(
            "The owner rejected your request to run `{}` ({}). It was not run and will not be.{why}\n\
             Do not attempt the same thing another way. Continue with work that does not depend on it, or finish with what you have.",
            request.tool, request.summary
        );
        self.publish_decision(&request, "rejected", &decided_by, None);
        let (resumed, not_resumed_reason) = self.continue_run_with(&request, note_for_run).await;
        Ok(ApprovalOutcome { request, result: None, resumed, not_resumed_reason })
    }

    /// Authorise, audit, then apply a decision on a held tool call. Returns the
    /// decided request and who decided (`user:<id>`).
    ///
    /// Order matters: the security check runs first and is what refuses
    /// non-humans; the approval store only ever sees a `decided_by` that came
    /// out of that check. If the store then refuses (already decided,
    /// expired), that is added to the audit trail as well.
    async fn decide(&self, actor: &aai_security::Actor, id: ApprovalId, verdict: Verdict, note: Option<&str>) -> CoreResult<(ApprovalRequest, String)> {
        let pending = self.tools.approvals().get(id).await?.ok_or_else(|| CoreError::NotFound { entity: "approval request", id: id.to_string() })?;
        let held = HeldAction {
            kind: "tool_call".into(),
            id: pending.id.to_string(),
            company: pending.company_id,
            risk: pending.risk,
            requires: ApproverRequirement::ByRisk,
            requested_by: Some(pending.employee_id),
            summary: pending.summary.clone(),
        };
        let decision = self.security.decide_approval(actor, &held, verdict, note).await?;
        let decided_by = decision.decided_by();
        let applied = match verdict {
            Verdict::Approve => self.tools.approvals().approve(id, &decided_by, note).await,
            Verdict::Deny => self.tools.approvals().reject(id, &decided_by, note).await,
        };
        match applied {
            Ok(request) => Ok((request, decided_by)),
            Err(e) => {
                if let Err(audit) = self.security.record_approval_not_applied(decision, &e.to_string()).await {
                    tracing::error!(error = %audit, approval = %id, "could not record that a decision was not applied");
                }
                Err(e.into())
            }
        }
    }

    /// The context an approved call runs in: the requesting employee's current
    /// permissions, the company's current policy, and the original workspace.
    async fn approved_context(&self, request: &ApprovalRequest) -> CoreResult<ToolContext> {
        let org_tools = self.org.effective_tools(request.employee_id).await?;
        let policy = match request.company_id {
            Some(c) => self.org.get_company(c).await?.policy.approval_policy,
            None => Default::default(),
        };
        let workspace = Workspace::new(&request.workspace_root)?;
        let mut ctx = ToolContext::new(request.run_id, request.employee_id, workspace)
            .with_permissions(permissions_for(&org_tools))
            .with_policy(policy)
            .with_emergency_stop(self.emergency_stop.clone());
        if let Some(t) = request.task_id {
            ctx = ctx.with_task(t);
        }
        if let Some(c) = request.company_id {
            ctx = ctx.with_company(c);
        }
        Ok(ctx)
    }

    fn publish_decision(&self, request: &ApprovalRequest, decision: &str, decided_by: &str, error: Option<&str>) {
        self.bus.publish(Event::new(
            EventKind::TaskUpdated,
            format!("The owner {decision} `{}`: {}", request.tool, request.summary),
            json!({
                "task_id": request.task_id, "company_id": request.company_id, "run_id": request.run_id,
                "employee_id": request.employee_id, "approval_id": request.id, "change": format!("approval_{decision}"),
                "tool": request.tool, "risk": request.risk, "decided_by": decided_by, "actor": Actor::Owner, "error": error,
            }),
        ));
    }

    /// Queue a message for the requesting run and make sure the run continues.
    async fn continue_run_with(&self, request: &ApprovalRequest, note: String) -> (bool, Option<String>) {
        let Some(task) = request.task_id else {
            return (false, Some("the request did not come from a task".into()));
        };
        let run = match self.engine.store().get(request.run_id).await {
            Ok(r) => r,
            Err(e) => return (false, Some(e.to_string())),
        };
        if run.status.is_terminal() {
            return (false, Some(format!("{}'s run had already ended", run.state.identity.name)));
        }
        // Decided: unless another of its calls is still held, the run may move again.
        if !has_pending_approval(&self.tools, &run).await {
            self.work.lock().awaiting.remove(&run.id);
        }
        let already_running = {
            let mut inner = self.work.lock();
            inner.notes.entry(request.run_id).or_default().push(note);
            inner.running.contains_key(&task)
        };
        if already_running {
            // The worker delivers the message when its current activation ends.
            return (true, None);
        }
        if run.status == AgentStatus::Paused && self.is_stopped() {
            return (false, Some("emergency stop is engaged".into()));
        }
        match self.start_task_work(task).await {
            Ok(_) => (true, None),
            Err(e) => (false, Some(e.to_string())),
        }
    }

    // ---- scripted mock (development and automated checks) ---------------

    /// Make every Mock account answer from this script, in order, before
    /// falling back to its usual echo. Used to exercise tool calls and
    /// approvals without a real model; never active unless called.
    pub async fn install_scripted_mock(&self, steps: Vec<MockStep>) {
        let provider = MockProvider::new(&["mock-fast", "mock-smart"]);
        for step in steps {
            provider.push(step);
        }
        *self.work.mock.lock().unwrap_or_else(|p| p.into_inner()) = Some(provider);
        self.apply_scripted_mock().await;
    }

    async fn apply_scripted_mock(&self) {
        let Some(provider) = self.work.mock.lock().unwrap_or_else(|p| p.into_inner()).clone() else { return };
        match self.gateway.accounts().await {
            Ok(accounts) => {
                for a in accounts.into_iter().filter(|a| a.provider == ProviderKind::Mock) {
                    self.gateway.install_provider(a.id, Arc::new(provider.clone()));
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not apply the mock script"),
        }
    }
}
