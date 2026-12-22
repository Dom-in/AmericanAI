//! Work execution: tasks being worked on by employees, in the background.
//!
//! One background worker per task at a time. `start_task_work` returns as soon
//! as the worker is registered; everything that happens afterwards arrives as
//! bus events, and a failure to drive the work is recorded (in memory and in
//! the event log), never dropped.
//!
//! The same module owns the human side of tool approvals: the owner approves or
//! rejects a held call here, the approved call runs exactly once, its real
//! result (or the rejection) is handed to the waiting run as the held call's
//! result, and the run is continued.

use crate::AppCore;
use crate::learning::ReviewOutcome;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, Refusal, RefusalCode};
use aai_gateway::{
    ChatResponse, ContentPart, Message, MockProvider, MockStep, ProviderKind, Role, StopReason,
    Usage,
};
use aai_runtime::{AgentStatus, ApprovalResolution, Run, RunControl, RuntimeError};
use aai_security::{ApproverRequirement, HeldAction, Verdict};
use aai_tasks::{Actor, ColumnKey, MoveOutcome, ProposedAssignment, Task, TaskStatus, Transition};
use aai_tools::{
    ApprovalId, ApprovalRequest, ApprovalStatus, CancellationToken, ToolContext, ToolResult,
    Workspace,
};
use aai_workforce::{RunCancellation, permissions_for, tool_output};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Reasons recorded on a run the engine paused (`RunState::status_reason`);
/// `run_status` recognises them.
pub(crate) const EMERGENCY_STOPPED: &str = "emergency stop is engaged";
pub(crate) const STOPPED_BY_OWNER: &str = "stopped by the owner";
pub(crate) const CALL_CANCELLED: &str = aai_runtime::CALL_CANCELLED;
pub(crate) const REQUEST_CUT_OFF: &str = aai_runtime::REQUEST_CUT_OFF;

/// A task that has a background worker right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActiveWork {
    pub task_id: TaskId,
    pub task_title: String,
    pub company_id: CompanyId,
    pub employee_id: Option<EmployeeId>,
    pub started_at: DateTime<Utc>,
    /// The owner asked for this work to stop; it pauses at its next step, also
    /// when it was asked before its run existed.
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

#[derive(Default)]
struct Inner {
    /// The one worker of each task. Whether it was asked to stop is on it
    /// (`stop_requested`), so the mark ends with the worker.
    running: HashMap<TaskId, ActiveWork>,
    /// Workers asked to stop whose request in flight is not waited for either.
    cut: HashSet<TaskId>,
    /// Ends the model request, or the outside agent, each worker waits for.
    requests: HashMap<TaskId, CancellationToken>,
    errors: HashMap<TaskId, WorkError>,
    recovery: Option<RecoveryReport>,
    /// What the accounts looked like when each waiting run last had to wait.
    /// A run is retried when they look different; one without an entry (a
    /// restart, or its employee was busy at the last retry) is retried anyway.
    waited_under: HashMap<RunId, String>,
    /// Runs held for approval that went on by themselves: where they were,
    /// and how often from that same place.
    went_on: HashMap<RunId, (Place, u32)>,
    /// Work held at pick-up by an owner pause, until it starts.
    held: HashMap<TaskId, crate::safety::HeldWork>,
    /// When each employee's last worker ended, for the wake cooldown.
    last_ended: HashMap<EmployeeId, DateTime<Utc>>,
    /// When each employee's wake timer last fired.
    timer_wakes: HashMap<EmployeeId, DateTime<Utc>>,
}

/// How far a run is: when it is held here again, going on did nothing.
type Place = (u32, Option<String>);

fn place(run: &Run) -> Place {
    let held = run.state.awaiting_approval.as_ref();
    (run.state.steps, held.map(|a| a.approval_id.clone()))
}

/// So often may a run held for approval go on by itself from the same place.
/// More would be a fault of the app, and it must not go round for hours.
const GO_ON_LIMIT: u32 = 3;

/// What the task says then.
const GOES_ROUND: &str = "it was started again several times and each time came back to wait for \
     an approval without doing anything, so it is not started by itself any more";

impl Inner {
    fn may_go_on(&self, run: &Run) -> bool {
        self.went_on
            .get(&run.id)
            .is_none_or(|(at, times)| *at != place(run) || *times < GO_ON_LIMIT)
    }

    fn goes_on(&mut self, run: &Run) {
        let now = place(run);
        let entry = self.went_on.entry(run.id).or_insert((now.clone(), 0));
        if entry.0 != now {
            *entry = (now, 0);
        }
        entry.1 += 1;
    }

    /// It could not be started after all.
    fn stays(&mut self, run: RunId) {
        if let Some(entry) = self.went_on.get_mut(&run) {
            entry.1 = entry.1.saturating_sub(1);
        }
    }

    /// The employee or the company has as much under way as allowed.
    fn no_room(
        &self,
        task: &Task,
        assignee: EmployeeId,
        at_once: usize,
        company_limit: usize,
    ) -> Option<CoreError> {
        let mine: Vec<&ActiveWork> = self
            .running
            .values()
            .filter(|w| w.employee_id == Some(assignee))
            .collect();
        if mine.len() >= at_once {
            return Some(employee_occupied(assignee, &mine));
        }
        let in_company = self
            .running
            .values()
            .filter(|w| w.company_id == task.company)
            .count();
        (in_company >= company_limit).then(|| company_full(task.company, company_limit, in_company))
    }

    /// Ask the worker of a task to stop. False when it has none.
    fn stop(&mut self, task: TaskId, cut_request: bool) -> bool {
        let Some(work) = self.running.get_mut(&task) else {
            return false;
        };
        work.stop_requested = true;
        if cut_request {
            self.cut.insert(task);
            if let Some(request) = self.requests.get(&task) {
                request.cancel();
            }
        }
        true
    }

    fn stop_asked(&self, task: TaskId) -> bool {
        self.running.get(&task).is_some_and(|w| w.stop_requested)
    }

    /// Take the worker off the list with every mark a Stop left on it, so
    /// that none reaches the next one.
    fn end(&mut self, task: TaskId) -> Option<ActiveWork> {
        self.cut.remove(&task);
        self.requests.remove(&task);
        self.running.remove(&task)
    }
}

/// Shared, in-memory state of the work layer. Never held across an await.
#[derive(Clone, Default)]
pub(crate) struct WorkState {
    inner: Arc<Mutex<Inner>>,
    /// Read while work or a chat reply starts, written while the database is
    /// compacted: a start waits for the compaction instead of failing in it.
    pub(crate) starts: Arc<tokio::sync::RwLock<()>>,
    /// Read while work starts, written while a program that work may use (Git)
    /// is updated: a start waits for the update (see `helper_apps`).
    pub(crate) program_updates: Arc<tokio::sync::RwLock<()>>,
    mock: Arc<Mutex<Option<MockProvider>>>,
    /// Overlaps between parallel tasks (see `overlap`).
    pub(crate) overlap: crate::overlap::OverlapState,
    /// Tasks waiting for the review queue (see `review_throttle`).
    pub(crate) review: crate::review_throttle::ReviewWaits,
}

impl WorkState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The maps hold no invariant a panicking holder could break.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether the owner asked the work on this task to stop.
    pub(crate) fn stop_asked(&self, task: TaskId) -> bool {
        self.lock().stop_asked(task)
    }

    /// Hand the worker of a task what ends its request in flight: cancelled
    /// by a Stop that does not wait, also one that came before.
    pub(crate) fn track_request(&self, task: TaskId, token: CancellationToken) {
        let mut inner = self.lock();
        if inner.cut.contains(&task) {
            token.cancel();
        }
        if inner.running.contains_key(&task) {
            inner.requests.insert(task, token);
        }
    }

    /// Record held work. True the first time it is held for this reason.
    pub(crate) fn note_held(&self, held: crate::safety::HeldWork) -> bool {
        let mut inner = self.lock();
        match inner.held.get(&held.task_id) {
            Some(h) if h.reason == held.reason => false,
            _ => {
                inner.held.insert(held.task_id, held);
                true
            }
        }
    }

    /// Drop everything noted about people and tasks that no longer exist.
    pub(crate) fn forget(&self, employees: &[EmployeeId], tasks: &[TaskId]) {
        let mut inner = self.lock();
        for t in tasks {
            inner.held.remove(t);
            inner.errors.remove(t);
        }
        for e in employees {
            inner.last_ended.remove(e);
            inner.timer_wakes.remove(e);
        }
    }

    pub(crate) fn release_held(&self, task: TaskId) {
        self.lock().held.remove(&task);
    }

    pub(crate) fn held(&self, company: Option<CompanyId>) -> Vec<crate::safety::HeldWork> {
        let mut out: Vec<_> = self
            .lock()
            .held
            .values()
            .filter(|h| company.is_none_or(|c| h.company_id == c))
            .cloned()
            .collect();
        out.sort_by_key(|h| h.since);
        out
    }

    /// When the employee's last worker ended, if one ended since startup.
    pub(crate) fn last_ended(&self, employee: EmployeeId) -> Option<DateTime<Utc>> {
        self.lock().last_ended.get(&employee).copied()
    }

    /// When the employee's wake timer last fired, if it has since startup.
    pub(crate) fn last_timer_wake(&self, employee: EmployeeId) -> Option<DateTime<Utc>> {
        self.lock().timer_wakes.get(&employee).copied()
    }

    /// A person answered what the run waits for.
    pub(crate) fn moved(&self, run: RunId) {
        self.lock().went_on.remove(&run);
    }

    pub(crate) fn note_timer_wake(&self, employee: EmployeeId, at: DateTime<Utc>) {
        self.lock().timer_wakes.insert(employee, at);
    }

    /// The engine's pause switch: the global emergency stop, or an owner's stop of this run.
    pub(crate) fn control(
        &self,
        emergency_stop: Arc<AtomicBool>,
        cancellation: RunCancellation,
    ) -> Arc<dyn RunControl> {
        Arc::new(StopSwitch {
            state: self.clone(),
            emergency_stop,
            cancellation,
        })
    }
}

struct StopSwitch {
    state: WorkState,
    emergency_stop: Arc<AtomicBool>,
    cancellation: RunCancellation,
}

impl RunControl for StopSwitch {
    fn should_pause(&self, run: &Run) -> Option<String> {
        if self.emergency_stop.load(Ordering::SeqCst) {
            return Some(EMERGENCY_STOPPED.to_string());
        }
        // By task: the Stop may be older than this run.
        run.task_id
            .is_some_and(|task| self.state.stop_asked(task))
            .then(|| STOPPED_BY_OWNER.to_string())
    }

    /// Not the token of the run's tool calls: quitting cancels those, but
    /// waits for the answer of the model.
    fn cut_off(&self, run: &Run) -> Option<CancellationToken> {
        let token = self.cancellation.app_token();
        if let Some(task) = run.task_id {
            self.state.track_request(task, token.clone());
        }
        Some(token)
    }
}

/// Removes the task from the running set when its worker ends, however it ends.
struct WorkerGuard {
    state: WorkState,
    task: TaskId,
    ended: bool,
}

impl WorkerGuard {
    /// The worker ends now. Whether it was asked to stop, up to this moment.
    fn finish(mut self) -> bool {
        self.end()
    }

    fn end(&mut self) -> bool {
        // Once only: the task may have its next worker already.
        if std::mem::replace(&mut self.ended, true) {
            return false;
        }
        let mut inner = self.state.lock();
        let Some(work) = inner.end(self.task) else {
            return false;
        };
        if let Some(e) = work.employee_id {
            inner.last_ended.insert(e, aai_core::now());
        }
        work.stop_requested
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.end();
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
        Text {
            text: String,
        },
        Tool {
            tool: String,
            #[serde(default)]
            arguments: serde_json::Value,
        },
    }
    let steps: Vec<Step> = serde_json::from_str(json_text)
        .map_err(|e| CoreError::Invalid(format!("mock script is not valid: {e}")))?;
    Ok(steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| match s {
            Step::Text { text } => MockStep::Text(text),
            Step::Tool { tool, arguments } => MockStep::Respond(ChatResponse {
                model: String::new(),
                message: Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: format!("script-{i}"),
                        name: tool,
                        arguments,
                    }],
                },
                stop_reason: StopReason::ToolUse,
                usage: Usage {
                    input_tokens: Some(1),
                    output_tokens: Some(1),
                    ..Default::default()
                },
            }),
        })
        .collect())
}

fn task_closed(task: &Task) -> CoreError {
    Refusal::new(
        RefusalCode::TaskClosed,
        format!("task \"{}\" is already {}", task.title, task.status),
    )
    .fact("task", task.title.clone())
    .about("task", task.id)
    .into()
}

fn task_unassigned(task: &Task) -> CoreError {
    Refusal::new(
        RefusalCode::TaskUnassigned,
        format!(
            "task \"{}\" has no assignee; assign it before starting work",
            task.title
        ),
    )
    .fact("task", task.title.clone())
    .about("task", task.id)
    .into()
}

/// The employee has as many tasks as they may have; `mine` is not empty.
fn employee_occupied(employee: EmployeeId, mine: &[&ActiveWork]) -> CoreError {
    if let [only] = mine {
        return Refusal::new(
            RefusalCode::EmployeeBusy,
            format!(
                "the assignee is already working on \"{}\"; an employee works on one task at a time",
                only.task_title
            ),
        )
        .fact("task", only.task_title.clone())
        .about("task", only.task_id)
        .about("employee", employee)
        .into();
    }
    Refusal::new(
        RefusalCode::EmployeeFull,
        format!(
            "the assignee is already working on {} tasks, the most their wake rules allow at once",
            mine.len()
        ),
    )
    .fact("count", mine.len())
    .about("employee", employee)
    .into()
}

fn company_full(company: CompanyId, limit: usize, working: usize) -> CoreError {
    Refusal::new(
        RefusalCode::CompanyFull,
        format!(
            "the company's policy allows {limit} employee(s) working at once and {working} already are"
        ),
    )
    .fact("limit", limit)
    .about("company", company)
    .into()
}

impl AppCore {
    // ---- starting and stopping -----------------------------------------

    /// Start (or continue) work on an assigned task in the background.
    ///
    /// Returns once the worker is registered. Refused while the emergency stop
    /// is engaged, when the task already has a worker, when its assignee is
    /// retired or suspended (see [`crate::left_assignee`]), when they are
    /// working on as many tasks as their wake rules allow (one by default) or
    /// held by an owner pause (see
    /// [`crate::safety::pauses`]), when the company is at its
    /// concurrent-work limit, and when the company runs overlapping tasks
    /// one after the other and this one shares files with work under way
    /// (it is started again when that work ends; see [`crate::overlap`]).
    pub async fn start_task_work(&self, task_id: TaskId) -> CoreResult<ActiveWork> {
        let _not_updating = self.work.program_updates.read().await;
        let _not_compacting = self.work.starts.read().await;
        self.ensure_running()?;
        self.refuse_if_handed_over(task_id).await?;
        let task = self.tasks.get_task(task_id).await?;
        self.ensure_company_running(task.company).await?;
        if task.status.is_terminal() {
            return Err(task_closed(&task));
        }
        let Some(assignee) = task.assignee else {
            return Err(task_unassigned(&task));
        };
        self.refuse_left_assignee(assignee).await?;
        let (at_once, limit) = self.work_limits(&task, assignee).await?;
        self.hold_if_paused(&task, assignee).await?;
        self.admit_outcome(&task, assignee).await?;
        self.hold_if_review_backlog(&task).await?;
        self.apply_scripted_mock().await;
        // Predicted before the gate (it may index the workspace); decided
        // and leased under it, so two starts cannot both miss each other.
        let footprint = self.predict_footprint(&task).await;
        let overlap_gate = self.work.overlap.gate.clone();
        let _gate = overlap_gate.lock().await;
        self.admit_overlap(&task, &footprint).await?;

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
                return Err(CoreError::Conflict(format!(
                    "task \"{}\" is already being worked on",
                    task.title
                )));
            }
            if let Some(no_room) = inner.no_room(&task, assignee, at_once, limit) {
                return Err(no_room);
            }
            inner.errors.remove(&task_id);
            inner.running.insert(task_id, work.clone());
        }
        // Stopping the company asks the work on the list to stop. If it was
        // stopped just before this work was listed, the check above was too
        // early to see it.
        if let Err(stopped) = self.ensure_company_running(task.company).await {
            self.work.lock().end(task_id);
            return Err(stopped);
        }
        self.work.review.remove(task_id);
        self.lease_started(&task, &footprint).await;
        let core = self.clone();
        tokio::spawn(async move { core.drive(task_id).await });
        self.spawn_lease_renewal(task_id);
        Ok(work)
    }

    /// How many tasks the assignee and the company may have under way at once.
    async fn work_limits(&self, task: &Task, assignee: EmployeeId) -> CoreResult<(usize, usize)> {
        let company = self.org.get_company(task.company).await?;
        let employee = self.org.wake_rules(assignee).await?;
        Ok((
            employee.max_concurrent_runs as usize,
            company.policy.max_concurrent_working as usize,
        ))
    }

    /// Refused when the assignee or the company has no room for `task` now.
    pub(crate) async fn check_room(&self, task: &Task, assignee: EmployeeId) -> CoreResult<()> {
        let (at_once, limit) = self.work_limits(task, assignee).await?;
        let no_room = self.work.lock().no_room(task, assignee, at_once, limit);
        no_room.map_or(Ok(()), Err)
    }

    async fn make_way(&self, task_id: TaskId) -> CoreResult<()> {
        let task = self.tasks.get_task(task_id).await?;
        self.close_run_left_behind(&task).await
    }

    /// The worker: drive the task's run until it settles.
    async fn drive(&self, task_id: TaskId) {
        let guard = WorkerGuard {
            state: self.work.clone(),
            task: task_id,
            ended: false,
        };
        let ended = match self.make_way(task_id).await {
            Ok(()) => self.dispatcher.work_on(task_id).await,
            Err(e) => Err(e),
        };
        // A run that is over, or could not be driven, gives up its leases; one
        // left waiting (approval, a model, a pause) keeps them until they lapse.
        let release_leases = match &ended {
            Ok(o) => o.run.status.is_terminal(),
            Err(_) => true,
        };
        let mut assignee = ended.as_ref().ok().map(|o| o.run.employee_id);
        let company = ended.as_ref().ok().map(|o| o.task.company);
        let mut stop_requested = false;
        if let Ok(outcome) = &ended
            && outcome.run.status.is_terminal()
        {
            self.work.moved(outcome.run.id);
        }
        // The chat does not call a reply ended while its messages are not settled.
        let settling = self.chat_settling(task_id);
        match ended {
            Ok(outcome) => {
                if outcome.run.status == AgentStatus::WaitingForResources {
                    // Tried again when the accounts look different from now.
                    match self.resources_now().await {
                        Ok((_, seen)) => {
                            let mut inner = self.work.lock();
                            inner.waited_under.insert(outcome.run.id, seen);
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "could not note why a run waits for a model")
                        }
                    }
                }
                // Before the worker is deregistered: work that starts next, and an
                // orderly shutdown, find what was learned from this one.
                self.record_model_outcome(&outcome.task, &outcome.run).await;
                stop_requested = guard.finish();
                self.bus.publish(Event::new(
                    EventKind::TaskUpdated,
                    format!("Work on \"{}\" ended: task is {}", outcome.task.title, outcome.task.status),
                    json!({
                        "task_id": task_id, "company_id": outcome.task.company, "run_id": outcome.run.id,
                        "employee_id": outcome.run.employee_id, "change": "work_ended",
                        "task_status": outcome.task.status, "run_status": outcome.run.status,
                    }),
                ));
                // A decision that arrived while this activation was ending found the
                // task still registered and left the continuing to it. The worker is
                // deregistered now, so check once more and continue if it was decided.
                if outcome.run.status == AgentStatus::WaitingForApproval
                    && !stop_requested
                    && !self.is_stopped()
                {
                    self.continue_if_decided(&outcome.run).await;
                }
            }
            Err(e) => {
                tracing::error!(task = %task_id, error = %e, "work on a task could not be driven");
                let error = WorkError {
                    task_id,
                    at: aai_core::now(),
                    code: e.code().to_string(),
                    message: e.to_string(),
                };
                self.work.lock().errors.insert(task_id, error);
                // The worker stays registered until its error is recorded, so
                // nobody sees the task idle without the failure that ended it.
                drop(guard);
                let task = self.tasks.get_task(task_id).await.ok();
                assignee = task.as_ref().and_then(|t| t.assignee);
                let company = task.map(|t| t.company);
                self.bus.publish(Event::new(
                    EventKind::AgentFailed,
                    format!("Work could not continue: {e}"),
                    json!({"task_id": task_id, "company_id": company, "reason": e.to_string(), "code": e.code(), "stage": "dispatch"}),
                ));
            }
        }
        self.overlap_work_ended(task_id, release_leases).await;
        self.chat_work_ended(task_id, assignee, settling).await;
        // A project on autopilot starts what has become ready; not when the
        // owner stopped this work.
        if !stop_requested {
            self.autopilot_work_ended(task_id).await;
        }
        // There is room again for work whose launch was answered meanwhile,
        // but not for what the owner stopped just now.
        if let Some(company) = company.filter(|_| !stop_requested) {
            self.continue_answered_launches(company).await;
        }
    }

    /// Continue a run held for approval once its held call has been decided.
    /// Returns whether a worker now drives it, and why not when it does not.
    ///
    /// Boxed: it starts a worker, whose worker may call it again.
    pub(crate) fn continue_if_decided<'a>(
        &'a self,
        run: &'a Run,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = (bool, Option<String>)> + Send + 'a>>
    {
        Box::pin(async move {
            let Some(task) = run.task_id else {
                return (false, Some("the run is not attached to a task".into()));
            };
            match self.dispatcher.approval_decided(run).await {
                Ok(true) => {}
                Ok(false) => {
                    return (
                        false,
                        Some("its held action is still waiting for a decision".into()),
                    );
                }
                Err(e) => {
                    tracing::warn!(run = %run.id, error = %e, "could not check whether a held call was decided");
                    return (false, Some(e.to_string()));
                }
            }
            if self.work.lock().running.contains_key(&task) {
                return (true, None);
            }
            if !self.work.lock().may_go_on(run) {
                tracing::error!(run = %run.id, task = %task, "a run held for approval goes round; it is held");
                let error = WorkError {
                    task_id: task,
                    at: aai_core::now(),
                    code: "goes_round".into(),
                    message: GOES_ROUND.into(),
                };
                self.work.lock().errors.insert(task, error);
                return (false, Some(GOES_ROUND.into()));
            }
            // Counted first: the worker may be back here before this returns.
            self.work.lock().goes_on(run);
            let started = self.start_task_work(task).await;
            if started.is_err() {
                self.work.lock().stays(run.id);
            }
            match started {
                Ok(_) => (true, None),
                // Started by a concurrent decision or by the ending worker: it is being driven.
                Err(e)
                    if e.code() == "conflict" && self.work.lock().running.contains_key(&task) =>
                {
                    tracing::debug!(task = %task, reason = %e, "run already continued");
                    (true, None)
                }
                Err(e) => (false, Some(e.to_string())),
            }
        })
    }

    /// Tell the router how the model's work on this task turned out.
    /// Work that failed or got stuck is learned from, and finished work shows
    /// whether what was learned before helped.
    async fn record_model_outcome(&self, task: &Task, run: &Run) {
        match task.status {
            TaskStatus::Failed | TaskStatus::Blocked => {
                self.learn_from_review(aai_tasks::Actor::System, task.id, ReviewOutcome::Failed)
                    .await;
            }
            TaskStatus::Completed | TaskStatus::Reviewing => {
                self.remeasure_lessons(task.id).await;
                self.offer_repeated_work(task, run).await;
            }
            _ => {}
        }
        let verified = match task.status {
            TaskStatus::Completed => true,
            TaskStatus::Failed => false,
            _ => return,
        };
        self.record_task_outcome(task, run, verified).await;
    }

    pub(crate) async fn record_task_outcome(&self, task: &Task, run: &Run, verified: bool) {
        let Some(model) = &run.state.current_model else {
            return;
        };
        let kind = task
            .spec
            .kind
            .clone()
            .unwrap_or_else(|| "general".to_string());
        let model = aai_router::ModelRef::new(model.account_id, model.model_id.clone());
        if let Err(e) = self
            .router
            .record_task_outcome(&model, &kind, verified)
            .await
        {
            tracing::warn!(task = %task.id, error = %e, "could not record the task outcome for the model");
        }
    }

    /// Ask a run that is executing to stop. Its model request or tool call in
    /// flight is cut off; the task then waits and can be started again later.
    pub async fn stop_run(&self, run_id: RunId) -> CoreResult<()> {
        self.ask_run_to_stop(run_id, true).await
    }

    /// Ask a run that is executing to stop after its step: a tool call is
    /// cancelled, but the answer the model is giving is waited for.
    pub(crate) async fn stop_run_after_step(&self, run_id: RunId) -> CoreResult<()> {
        self.ask_run_to_stop(run_id, false).await
    }

    async fn ask_run_to_stop(&self, run_id: RunId, cut_request: bool) -> CoreResult<()> {
        let run = self.engine.store().get(run_id).await?;
        let Some(task) = run.task_id else {
            return Err(CoreError::Conflict(
                "this run is not attached to a task and is not executing".into(),
            ));
        };
        // A run that is over is not what works on the task now.
        if run.status.is_terminal() || !self.work.lock().stop(task, cut_request) {
            return Err(CoreError::Conflict(format!(
                "{} is not working right now",
                run.state.identity.name
            )));
        }
        self.cancellation.cancel_run(run_id);
        Ok(())
    }

    /// Stop the work on a task (if any is executing) and wait until its worker has ended.
    pub async fn stop_task_work(&self, task_id: TaskId, wait: Duration) -> CoreResult<()> {
        if !self.is_task_running(task_id) {
            return Ok(());
        }
        // A tool call can be cancelled once the run exists; until then keep asking.
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if !self.is_task_running(task_id) {
                return Ok(());
            }
            self.ask_work_to_stop(task_id, true).await;
            if tokio::time::Instant::now() >= deadline {
                return Err(CoreError::Conflict("the employee has not reached a point where the work can stop yet; try again in a moment".into()));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub fn is_task_running(&self, task_id: TaskId) -> bool {
        self.work.lock().running.contains_key(&task_id)
    }

    /// Ask a task's work to stop, whether its run exists yet or not: one made
    /// after this stops before its first step. False when nothing works on it.
    pub(crate) async fn ask_work_to_stop(&self, task_id: TaskId, cut_request: bool) -> bool {
        if !self.work.lock().stop(task_id, cut_request) {
            return false;
        }
        match self.dispatcher.open_run(task_id).await {
            Ok(Some(run)) => {
                self.cancellation.cancel_run(run.id);
            }
            Ok(None) => {}
            // The mark stands: the run stops at its next step.
            Err(e) => {
                tracing::warn!(task = %task_id, error = %e, "could not look for the run of work that was asked to stop");
            }
        }
        true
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
        let runs = self.engine.waiting_for_resources().await?;
        self.resume_runs(runs).await
    }

    async fn resume_runs(&self, runs: Vec<Run>) -> CoreResult<Vec<ResumeAttempt>> {
        let mut out = Vec::new();
        for run in runs {
            let Some(task) = run.task_id else {
                out.push(ResumeAttempt {
                    run_id: run.id,
                    task_id: None,
                    started: false,
                    error: Some("the run is not attached to a task".into()),
                });
                continue;
            };
            let error = match self.start_task_work(task).await {
                Ok(_) => None,
                Err(e) => {
                    // The employee or the company was busy: try again soon. A
                    // pause, an overlap and a full review queue start what
                    // they hold again themselves.
                    if e.code() == "conflict" && !self.waits_elsewhere(run.company_id, task).await?
                    {
                        self.work.lock().waited_under.remove(&run.id);
                    }
                    Some(e.to_string())
                }
            };
            out.push(ResumeAttempt {
                run_id: run.id,
                task_id: Some(task),
                started: error.is_none(),
                error,
            });
        }
        Ok(out)
    }

    /// The accounts that can take work now, and what the router still blocks:
    /// a usable account behind an open breaker serves nothing.
    async fn resources_now(&self) -> CoreResult<(bool, String)> {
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
        let mut blocked = self.router.blocked_now().await?;
        blocked.sort();
        Ok((
            !usable.is_empty(),
            format!("{}|{}", usable.join(","), blocked.join(",")),
        ))
    }

    async fn waits_elsewhere(&self, company: Option<CompanyId>, task: TaskId) -> CoreResult<bool> {
        match company {
            Some(c) => Ok(self.work.review.list(c).iter().any(|w| w.task_id == task)
                || self.held_elsewhere(c, task).await?),
            None => Ok(false),
        }
    }

    /// Retry the waiting runs for which the accounts look different from when
    /// they had to wait (a cooldown ended, an account was added, tested or
    /// repaired), and those whose employee was busy at the last retry.
    /// Returns the attempts made, if any were.
    pub async fn resume_waiting_if_resources_changed(&self) -> CoreResult<Vec<ResumeAttempt>> {
        if self.is_stopped() {
            return Ok(Vec::new());
        }
        let mut runs = self.engine.waiting_for_resources().await?;
        {
            let mut inner = self.work.lock();
            let waiting: HashSet<RunId> = runs.iter().map(|r| r.id).collect();
            inner.waited_under.retain(|id, _| waiting.contains(id));
        }
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let (any_usable, resources) = self.resources_now().await?;
        if !any_usable {
            return Ok(Vec::new());
        }
        {
            let mut inner = self.work.lock();
            let inner = &mut *inner;
            runs.retain(|r| {
                !r.task_id.is_some_and(|t| inner.running.contains_key(&t))
                    && inner.waited_under.get(&r.id) != Some(&resources)
            });
            for r in &runs {
                inner.waited_under.insert(r.id, resources.clone());
            }
        }
        self.resume_runs(runs).await
    }

    /// Something other than the accounts changed that waiting runs depend on:
    /// the next check on the timer tries them again.
    pub(crate) fn retry_waiting_soon(&self) {
        self.work.lock().waited_under.clear();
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
                    Ok(attempts) if !attempts.is_empty() => tracing::info!(
                        count = attempts.len(),
                        "retried runs that were waiting for a model"
                    ),
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(error = %e, "could not check runs waiting for a model")
                    }
                }
                if let Err(e) = core.start_ended_overlap_waits().await {
                    tracing::warn!(error = %e, "could not check tasks that waited for another task");
                }
                if let Err(e) = core.autopilot_tick().await {
                    tracing::warn!(error = %e, "could not carry on the projects on autopilot");
                }
            }
        });
    }

    /// Call once at startup. Reconciles runs that were mid-execution when the
    /// application last stopped, heals task readiness, and continues the
    /// interrupted runs unless the emergency stop is engaged.
    pub async fn recover_interrupted_work(&self) -> CoreResult<RecoveryReport> {
        let mut report = RecoveryReport::default();
        // Leases of runs that were working when the application stopped.
        self.clear_stale_leases().await?;
        self.ext_withdraw_stale_questions().await?;
        for company in self.org.list_companies().await? {
            report.readiness_changes += self.tasks.refresh_readiness(company.id).await?.len();
        }
        for run in self.engine.recover_interrupted().await? {
            let (resumed, why) = match run.task_id {
                None => (false, Some("the run is not attached to a task".to_string())),
                Some(_) if self.is_stopped() => {
                    (false, Some("emergency stop is engaged".to_string()))
                }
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
        // Runs held for approval stay waiting, except those whose call was
        // decided before the restart but not yet handed to the run.
        for run in self.engine.waiting_for_approval().await? {
            if !self.dispatcher.approval_decided(&run).await? {
                continue;
            }
            let (resumed, why) = if self.is_stopped() {
                (false, Some("emergency stop is engaged".to_string()))
            } else {
                self.continue_if_decided(&run).await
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
        self.chat_recover().await?;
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
    pub async fn assignment_proposals(
        &self,
        company: CompanyId,
        limit: usize,
    ) -> CoreResult<Vec<ProposedAssignment>> {
        Ok(self
            .tasks
            .next_assignments(company, &self.staff, limit)
            .await?)
    }

    /// Assign a task to an employee and start work on it, also again when it
    /// failed (a new run, the old one stays in the history). One still in
    /// Backlog or Planned is first moved to Ready, which the task engine
    /// refuses while dependencies are incomplete.
    pub async fn assign_and_start(
        &self,
        task_id: TaskId,
        employee: EmployeeId,
    ) -> CoreResult<ActiveWork> {
        self.ensure_running()?;
        // Before anything about the task changes.
        self.refuse_left_assignee(employee).await?;
        let tasks = self.owner_tasks();
        let task = tasks.get_task(task_id).await?;
        if matches!(
            task.status,
            TaskStatus::Backlog | TaskStatus::Planned | TaskStatus::Failed
        ) {
            tasks
                .transition(task_id, Transition::to(TaskStatus::Ready))
                .await?;
        }
        tasks.assign(task_id, employee).await?;
        self.start_task_work(task_id).await
    }

    // ---- board ---------------------------------------------------------

    /// Move a task to a board column as the owner. A move that would take a
    /// task out from under a working employee is not applied unless
    /// `interrupt` is set, in which case the run is stopped first.
    pub async fn board_move(
        &self,
        task_id: TaskId,
        column: ColumnKey,
        interrupt: bool,
    ) -> CoreResult<MoveOutcome> {
        let first = self
            .tasks
            .move_task(task_id, column.clone(), Actor::Owner)
            .await?;
        if !interrupt || !matches!(first, MoveOutcome::RequiresInterrupt { .. }) {
            return Ok(first);
        }
        self.stop_task_work(task_id, Duration::from_secs(60))
            .await?;
        Ok(self
            .tasks
            .confirm_move(task_id, column, Actor::Owner)
            .await?)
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
    pub async fn approve_tool_call(
        &self,
        actor: &aai_security::Actor,
        id: ApprovalId,
        note: Option<String>,
    ) -> CoreResult<ApprovalOutcome> {
        // An approval given while stopped could not run; keep it pending instead.
        self.ensure_running()?;
        if let Some(held) = self.tools.approvals().get(id).await? {
            self.refuse_left_requester(&held).await?;
        }
        let (approved, decided_by) = self
            .decide(actor, id, Verdict::Approve, note.as_deref())
            .await?;
        self.run_approved(approved, &decided_by, None).await
    }

    /// Run a request that was just approved, once, and hand the result to the
    /// employee. `told` goes in front of the result the employee sees.
    pub(crate) async fn run_approved(
        &self,
        approved: ApprovalRequest,
        decided_by: &str,
        told: Option<String>,
    ) -> CoreResult<ApprovalOutcome> {
        let id = approved.id;
        let result = match self.approved_context(&approved).await {
            // Undo snapshots of the files it changes first (undo_hooks).
            Ok(ctx) => self.invoke_approved_guarded(&ctx, &approved).await?,
            Err(e) => {
                // Approved but not runnable (employee gone, workspace missing): say so.
                let request = self.tools.approvals().get(id).await?.unwrap_or(approved);
                self.tools.approvals().discard_hidden(&request).await;
                self.publish_decision(&request, "approved", decided_by, Some(&e.to_string()));
                return Err(CoreError::Conflict(format!(
                    "the request was approved but could not be run: {e}"
                )));
            }
        };
        let request = self.tools.approvals().get(id).await?.unwrap_or(approved);
        self.publish_decision(
            &request,
            "approved",
            decided_by,
            result.error.as_ref().map(|e| e.message.as_str()),
        );
        if request.status != ApprovalStatus::Executed {
            // Refused before the call was claimed: nothing ran, and the run keeps waiting.
            self.tools.approvals().discard_hidden(&request).await;
            let why = format!(
                "the approved call was not run: {}",
                result.render_for_model()
            );
            return Ok(ApprovalOutcome {
                request,
                result: Some(result),
                resumed: false,
                not_resumed_reason: Some(why),
            });
        }
        let mut output = tool_output(&result);
        if let Some(told) = told {
            output.content.insert_str(0, &told);
        }
        let (resumed, not_resumed_reason) = self
            .hand_decision_to_run(&request, ApprovalResolution::Approved { output })
            .await;
        Ok(ApprovalOutcome {
            request,
            result: Some(result),
            resumed,
            not_resumed_reason,
        })
    }

    /// Reject a held tool call. It can never run. The employee is told and
    /// continues without it. Human only, checked like `approve_tool_call`.
    pub async fn reject_tool_call(
        &self,
        actor: &aai_security::Actor,
        id: ApprovalId,
        reason: Option<String>,
    ) -> CoreResult<ApprovalOutcome> {
        let (request, decided_by) = self
            .decide(actor, id, Verdict::Deny, reason.as_deref())
            .await?;
        self.publish_decision(&request, "rejected", &decided_by, None);
        let reason = reason
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        let (resumed, not_resumed_reason) = self
            .hand_decision_to_run(&request, ApprovalResolution::Rejected { reason })
            .await;
        Ok(ApprovalOutcome {
            request,
            result: None,
            resumed,
            not_resumed_reason,
        })
    }

    /// Authorise, audit, then apply a decision on a held tool call. Returns the
    /// decided request and who decided (`user:<id>`).
    ///
    /// Order matters: the security check runs first and is what refuses
    /// non-humans; the approval store only ever sees a `decided_by` that came
    /// out of that check. If the store then refuses (already decided,
    /// expired), that is added to the audit trail as well.
    async fn decide(
        &self,
        actor: &aai_security::Actor,
        id: ApprovalId,
        verdict: Verdict,
        note: Option<&str>,
    ) -> CoreResult<(ApprovalRequest, String)> {
        let pending = self
            .tools
            .approvals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::NotFound {
                entity: "approval request",
                id: id.to_string(),
            })?;
        let held = HeldAction {
            kind: "tool_call".into(),
            id: pending.id.to_string(),
            company: pending.company_id,
            risk: pending.risk,
            requires: ApproverRequirement::ByRisk,
            requested_by: Some(pending.employee_id),
            summary: pending.summary.clone(),
        };
        let decision = self
            .security
            .decide_approval(actor, &held, verdict, note)
            .await?;
        let decided_by = decision.decided_by();
        let applied = match verdict {
            Verdict::Approve => self.tools.approvals().approve(id, &decided_by, note).await,
            Verdict::Deny => self.tools.approvals().reject(id, &decided_by, note).await,
        };
        match applied {
            Ok(request) => {
                // Repeated identical approvals can lead to a suggested grant.
                if verdict == Verdict::Approve {
                    self.note_one_time_approval(&decision, id).await;
                }
                Ok((request, decided_by))
            }
            Err(e) => {
                if let Err(audit) = self
                    .security
                    .record_approval_not_applied(decision, &e.to_string())
                    .await
                {
                    tracing::error!(error = %audit, approval = %id, "could not record that a decision was not applied");
                }
                Err(e.into())
            }
        }
    }

    /// The context an approved call runs in: the requesting employee's current
    /// permissions, the company's current policy, and the original workspace.
    pub(crate) async fn approved_context(
        &self,
        request: &ApprovalRequest,
    ) -> CoreResult<ToolContext> {
        let org_tools = self.org.effective_tools(request.employee_id).await?;
        let policy = self.org.approval_policy_of(request.employee_id).await?;
        let workspace = Workspace::new(&request.workspace_root)?;
        let mut ctx = ToolContext::new(request.run_id, request.employee_id, workspace)
            .with_permissions(permissions_for(&org_tools))
            .with_policy(policy)
            .with_emergency_stop(self.emergency_stop.clone())
            .with_cancel(self.cancellation.app_token())
            .with_grants(self.grant_check.clone());
        if let Some(t) = request.task_id {
            ctx = ctx.with_task(t);
        }
        if let Some(c) = request.company_id {
            ctx = ctx.with_company(c);
        }
        // The run's package network limit still applies; the gatekeeper adds
        // only the hosts this approved call names.
        if let Some(scope) = self.network_scopes.get(request.run_id) {
            ctx = ctx.with_network_scope(scope);
        }
        Ok(ctx)
    }

    fn publish_decision(
        &self,
        request: &ApprovalRequest,
        decision: &str,
        decided_by: &str,
        error: Option<&str>,
    ) {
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

    /// Give the waiting run the held call's result (the approved call's real
    /// output, or the rejection) and make sure the run continues.
    async fn hand_decision_to_run(
        &self,
        request: &ApprovalRequest,
        decision: ApprovalResolution,
    ) -> (bool, Option<String>) {
        match self
            .engine
            .resolve_approval(request.run_id, &request.id.to_string(), decision)
            .await
        {
            // Already applied (or nothing is held for it any more): the run reads it itself.
            Ok(()) | Err(RuntimeError::NotAwaitingApproval { .. }) => {}
            Err(e) => {
                tracing::error!(run = %request.run_id, approval = %request.id, error = %e, "could not hand the decision to the run");
                return (
                    false,
                    Some(format!(
                        "the decision is recorded but could not be handed to the run: {e}"
                    )),
                );
            }
        }
        if request.task_id.is_none() {
            return (false, Some("the request did not come from a task".into()));
        }
        let run = match self.engine.store().get(request.run_id).await {
            Ok(r) => r,
            Err(e) => return (false, Some(e.to_string())),
        };
        if run.status.is_terminal() {
            return (
                false,
                Some(format!(
                    "{}'s run had already ended",
                    run.state.identity.name
                )),
            );
        }
        if self.is_stopped() {
            return (false, Some("emergency stop is engaged".into()));
        }
        self.continue_if_decided(&run).await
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
        let Some(provider) = self
            .work
            .mock
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        else {
            return;
        };
        match self.gateway.accounts().await {
            Ok(accounts) => {
                for a in accounts
                    .into_iter()
                    .filter(|a| a.provider == ProviderKind::Mock)
                {
                    self.gateway
                        .install_provider(a.id, Arc::new(provider.clone()));
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not apply the mock script"),
        }
    }
}

#[cfg(test)]
mod tests;
