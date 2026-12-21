//! The one line under a conversation or run: what is true now, why, and
//! whether the owner can press "Keep going".
//!
//! Built only from recorded state: the run's status and the cause the runtime
//! stored when it stopped ([`StopCause`]), the task's status, and what would
//! hold work back this minute (emergency stop, stopped company, owner pause,
//! undecided approval, spent budget). Nothing here reads the transcript or
//! the result text: an employee saying "I will carry on" changes nothing.
//!
//! [`AppCore::keep_going`] is not a second way to start work. It continues
//! through [`AppCore::start_task_work`], whose checks (and the budget gate in
//! front of every model call) apply as to any other start; the blocks listed
//! here only tell the owner beforehand what to do first.

use crate::AppCore;
use crate::work::{
    ActiveWork, CALL_CANCELLED, EMERGENCY_STOPPED, REQUEST_CUT_OFF, STOPPED_BY_OWNER,
};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::PERM_CHANGE_FILES;
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{Task, TaskStatus};
use aai_workforce::{
    BUDGET_BLOCKED, BUDGET_CHECK_FAILED, CALL_LIMITED, LaunchWait, NO_TOKEN_LIMIT_SENT,
    ORG_PAUSE_PREFIX, parked_by_pause,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;

/// How many of an employee's newest runs are looked at for their chat line.
const RECENT: i64 = 50;

/// The word the line starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Working,
    Done,
    /// Goes on when something outside the app or a decision arrives.
    Waiting,
    /// Nothing is running and nothing will start on its own.
    Stopped,
}

/// Why, as recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunReason {
    Working,
    /// Asked to stop; it ends after the step in flight.
    Stopping,
    Finished,
    /// The work is handed in and waits for a check.
    InReview,
    Approval,
    /// The approval was decided, but the work has not started again.
    Decided,
    /// It waited for the owner to allow the AI app, and that question is no
    /// longer there: the app's settings changed. Starting it asks again.
    AskAgain,
    /// A provider's usage limit.
    ModelLimit,
    /// No connected model can take the work now.
    NoModel,
    /// The provider refused the key or sign-in.
    ModelSignIn,
    /// The model failed or refused the request.
    ModelError,
    BudgetCap,
    /// The budget could not be read, so no model was called.
    BudgetUnchecked,
    OwnerPause,
    EmergencyStop,
    StoppedByOwner,
    /// The application closed, or the PC stopped, in the middle of it.
    Interrupted,
    StepLimit,
    LoopBreaker,
    /// The employee reported that it cannot go on.
    Blocker,
    LaunchRefused,
    /// An external agent did not start: a token limit applies and it has
    /// no documented way to hold a run to a number of tokens.
    NoRunLimit,
    /// An external agent did not start: the owner has not chosen which
    /// company works in the connected repository.
    RepositoryCompany,
    /// It did not start: several repositories could hold the work.
    ChooseRepository,
    /// It did not start: the repository is not on this computer.
    DownloadRepository,
    /// It did not start: the owner has not let employees work in the
    /// repository.
    RepositoryClosed,
    /// It did not start: the AI app loads settings from the repository, and
    /// the owner has not trusted it.
    RepositoryNotTrusted,
    /// It did not start: its folder holds agent settings nobody checked.
    AgentFiles,
    /// It did not start: the owner has not allowed the employee to change
    /// files.
    FilesNotAllowed,
    /// The same, and the company's rules forbid it too. Allowing it changes
    /// those, which also reaches others who have the permission.
    FilesNotAllowedCompany,
    /// It did not start: the AI app is too old to be held to the folder.
    AgentTooOld,
    /// The AI app wanted to change files, was not allowed to, and changed
    /// nothing. `detail` names them.
    ChangesDenied,
    /// The work is handed in, but some files could not be changed.
    SomeChangesDenied,
    /// The work is handed in, but no file was changed.
    NothingChanged,
    /// It did not start: git is not installed.
    GitMissing,
    /// No AI was called: a token limit applies, and the account cannot be
    /// held to a number of output tokens (a ChatGPT plan).
    NoTokenLimitSent,
    Rewound,
    /// Work could not be driven; see `detail`.
    WorkError,
    /// The task was finished or cancelled while the run was open.
    TaskClosed,
    Paused,
    Failed,
}

/// What "Keep going" would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepGoing {
    /// The same run goes on from its last saved step.
    Continue,
    /// The run is over: the task is started again with a new run. Files the
    /// old one changed stay as they are.
    StartAgain,
}

/// What the owner must do before the work can go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepGoingBlock {
    NoTask,
    TaskClosed,
    NewerRun,
    TaskPaused,
    /// The task is on hold elsewhere on the board (backlog, planned, or
    /// handed in): open it there.
    TaskMoved,
    NoAssignee,
    Reassigned,
    EmergencyStop,
    CompanyStopped,
    OwnerPause,
    Approval,
    Budget,
    /// The employee is at the number of tasks they may work on at once.
    Busy,
}

impl KeepGoingBlock {
    fn message(self) -> &'static str {
        match self {
            Self::NoTask => "this work is not attached to a task, so it cannot be continued",
            Self::TaskClosed => "the task is closed",
            Self::NewerRun => "the task was already continued in a newer run",
            Self::TaskPaused => "the task is paused; resume it first",
            Self::TaskMoved => "the task was moved on the board; open it to start it",
            Self::NoAssignee => "the task has no employee; assign it first",
            Self::Reassigned => "the task now belongs to another employee",
            Self::EmergencyStop => "emergency stop is engaged; release it first",
            Self::CompanyStopped => "the company's work is stopped; start it first",
            Self::OwnerPause => "the employee is paused; lift the pause first",
            Self::Approval => "an action waits for your decision; decide on it first",
            Self::Budget => "the spending limit is reached; raise it first",
            Self::Busy => "the employee is working on another task",
        }
    }
}

/// The line, as data: the screens put it into words.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunStatusLine {
    pub run_id: RunId,
    pub task_id: Option<TaskId>,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub phase: RunPhase,
    pub reason: RunReason,
    /// When the run last changed.
    pub since: DateTime<Utc>,
    /// Model turns taken.
    pub steps: u32,
    /// The tool call waiting for a decision.
    pub approval_id: Option<String>,
    pub tool: Option<String>,
    /// When a provider or a budget said work may be possible again; never a
    /// promise that it starts by itself. Only while in the future.
    pub retry_at: Option<DateTime<Utc>>,
    /// The recorded error or pause note, from the application or a provider.
    /// Never an employee's own words.
    pub detail: Option<String>,
    /// `None` while working, when done, or when `blocked_by` says why not.
    pub keep_going: Option<KeepGoing>,
    pub blocked_by: Option<KeepGoingBlock>,
}

/// Why a run that nothing drives is where it is, from its record alone.
pub(crate) fn reason_of(run: &Run) -> (RunPhase, RunReason) {
    use RunPhase::{Done, Stopped, Waiting};
    let cause = run.state.stop_cause.as_ref();
    match run.status {
        AgentStatus::Completed => match cause {
            Some(StopCause::ChangesDenied) => (Waiting, RunReason::SomeChangesDenied),
            Some(StopCause::NothingChanged) => (Waiting, RunReason::NothingChanged),
            _ => (Done, RunReason::Finished),
        },
        AgentStatus::WaitingForApproval => (Waiting, RunReason::Approval),
        AgentStatus::WaitingForResources => match cause {
            Some(StopCause::Model { code }) => model_reason(code),
            _ => (Waiting, RunReason::NoModel),
        },
        AgentStatus::Paused => (Stopped, pause_reason(run)),
        AgentStatus::Blocked => (
            Stopped,
            match cause {
                Some(StopCause::LoopBreaker) => RunReason::LoopBreaker,
                Some(StopCause::LaunchRefused) => RunReason::LaunchRefused,
                Some(StopCause::NoRunLimit) => RunReason::NoRunLimit,
                Some(StopCause::RepositoryCompany) => RunReason::RepositoryCompany,
                Some(StopCause::ChooseRepository) => RunReason::ChooseRepository,
                Some(StopCause::DownloadRepository) => RunReason::DownloadRepository,
                Some(StopCause::RepositoryClosed) => RunReason::RepositoryClosed,
                Some(StopCause::RepositoryNotTrusted) => RunReason::RepositoryNotTrusted,
                Some(StopCause::AgentFiles) => RunReason::AgentFiles,
                Some(StopCause::GitMissing) => RunReason::GitMissing,
                Some(StopCause::FilesNotAllowed) => RunReason::FilesNotAllowed,
                Some(StopCause::AgentTooOld) => RunReason::AgentTooOld,
                Some(StopCause::ChangesDenied) => RunReason::ChangesDenied,
                _ => RunReason::Blocker,
            },
        ),
        AgentStatus::Failed => (
            Stopped,
            match cause {
                Some(StopCause::StepLimit) => RunReason::StepLimit,
                Some(StopCause::RequestRejected { .. }) => RunReason::ModelError,
                _ => RunReason::Failed,
            },
        ),
        // Recorded as working, but nothing is driving it.
        _ => (Stopped, RunReason::Interrupted),
    }
}

fn model_reason(code: &str) -> (RunPhase, RunReason) {
    match code {
        c if c == BUDGET_BLOCKED => (RunPhase::Stopped, RunReason::BudgetCap),
        c if c == BUDGET_CHECK_FAILED => (RunPhase::Stopped, RunReason::BudgetUnchecked),
        // A job's own spending limit ("Own this result"): no AI was asked.
        c if c == CALL_LIMITED => (RunPhase::Stopped, RunReason::BudgetCap),
        c if c == NO_TOKEN_LIMIT_SENT => (RunPhase::Stopped, RunReason::NoTokenLimitSent),
        "rate_limited" | "quota_exhausted" => (RunPhase::Waiting, RunReason::ModelLimit),
        "auth" | "missing_credential" | "account_missing" => {
            (RunPhase::Stopped, RunReason::ModelSignIn)
        }
        "no_route" => (RunPhase::Waiting, RunReason::NoModel),
        _ => (RunPhase::Stopped, RunReason::ModelError),
    }
}

/// A paused run's reason is always written by the application.
fn pause_reason(run: &Run) -> RunReason {
    if run.state.stop_cause == Some(StopCause::Rewound) {
        return RunReason::Rewound;
    }
    if parked_by_pause(run) {
        return RunReason::OwnerPause;
    }
    match run.state.status_reason.as_deref() {
        Some(EMERGENCY_STOPPED) => RunReason::EmergencyStop,
        Some(STOPPED_BY_OWNER | CALL_CANCELLED | REQUEST_CUT_OFF) => RunReason::StoppedByOwner,
        _ => RunReason::Paused,
    }
}

/// Whether `status_reason` is the application's or a provider's text for this
/// reason, so it may be shown as a fact.
fn shows_detail(reason: RunReason) -> bool {
    matches!(
        reason,
        RunReason::ModelLimit
            | RunReason::AgentFiles
            | RunReason::ChangesDenied
            | RunReason::SomeChangesDenied
            | RunReason::NoModel
            | RunReason::ModelSignIn
            | RunReason::ModelError
            | RunReason::BudgetCap
            | RunReason::BudgetUnchecked
            | RunReason::OwnerPause
    )
}

impl AppCore {
    /// The line for one run. Needs `task.view` in the run's company.
    pub async fn run_status(&self, actor: &Actor, run_id: RunId) -> CoreResult<RunStatusLine> {
        let run = self.engine.store().get(run_id).await?;
        self.allow_run(actor, Action::TaskView, &run).await?;
        self.run_status_line(&run).await
    }

    /// The line for an employee's conversation: the run that is working now,
    /// else the one that changed last. `None` when they never had one.
    pub async fn employee_run_status(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<Option<RunStatusLine>> {
        let company = self.org.get_employee(employee).await?.company_id;
        self.security
            .require(
                actor,
                Action::TaskView,
                &Resource::Employee {
                    company,
                    employee: Some(employee),
                },
            )
            .await?;
        let runs = self
            .engine
            .store()
            .list_for_employee(employee, RECENT)
            .await?;
        let latest = runs
            .iter()
            .max_by_key(|r| (self.is_driven(r), r.updated_at));
        match latest {
            Some(run) => Ok(Some(self.run_status_line(run).await?)),
            None => Ok(None),
        }
    }

    /// Continue a stopped run as `actor`, or start its task again when the run
    /// is over. Needs `task.update` in the run's company; audited. Refused
    /// with what to do first while something holds the work.
    pub async fn keep_going(&self, actor: &Actor, run_id: RunId) -> CoreResult<ActiveWork> {
        let run = self.engine.store().get(run_id).await?;
        let resource = self.allow_run(actor, Action::TaskUpdate, &run).await?;
        let line = self.run_status_line(&run).await?;
        if let Some(block) = line.blocked_by {
            return Err(CoreError::Conflict(block.message().into()));
        }
        let (Some(how), Some(task_id)) = (line.keep_going, run.task_id) else {
            return Err(CoreError::Conflict(
                if line.phase == RunPhase::Working {
                    "the work is already going on"
                } else {
                    "this work is finished; there is nothing to continue"
                }
                .into(),
            ));
        };
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &resource,
                json!({ "change": "keep_going", "how": how, "task_id": task_id, "stopped_by": line.reason }),
            )
            .await?;
        if self.tasks.get_task(task_id).await?.status == TaskStatus::Failed {
            self.owner_tasks().retry(task_id).await?;
        }
        self.start_task_work(task_id).await
    }

    async fn allow_run(&self, actor: &Actor, action: Action, run: &Run) -> CoreResult<Resource> {
        let resource = Resource::Run {
            company: self.run_company(run.id, run.employee_id).await?,
            run: Some(run.id),
        };
        self.security.require(actor, action, &resource).await?;
        Ok(resource)
    }

    /// Something in this process is working on the run right now.
    fn is_driven(&self, run: &Run) -> bool {
        !run.status.is_terminal()
            && (self.engine.is_executing(run.id)
                || run.task_id.is_some_and(|t| self.is_task_running(t)))
    }

    pub(crate) async fn run_status_line(&self, run: &Run) -> CoreResult<RunStatusLine> {
        let mut line = RunStatusLine {
            run_id: run.id,
            task_id: run.task_id,
            employee_id: run.employee_id,
            employee_name: run.state.identity.name.clone(),
            phase: RunPhase::Working,
            reason: RunReason::Working,
            since: run.finished_at.unwrap_or(run.updated_at),
            steps: run.state.steps,
            approval_id: None,
            tool: None,
            retry_at: None,
            detail: None,
            keep_going: None,
            blocked_by: None,
        };
        if self.is_driven(run) {
            let stopping = self
                .work_running()
                .iter()
                .any(|w| Some(w.task_id) == run.task_id && w.stop_requested);
            if stopping {
                line.reason = RunReason::Stopping;
            }
            return Ok(line);
        }
        (line.phase, line.reason) = reason_of(run);
        let task = match run.task_id {
            Some(id) => match self.tasks.get_task(id).await {
                Ok(t) => Some(t),
                Err(e) => match CoreError::from(e) {
                    // Deleted since: the run is what is left.
                    CoreError::NotFound { .. } => None,
                    e => return Err(e),
                },
            },
            None => None,
        };
        if run.status == AgentStatus::Completed {
            if task
                .as_ref()
                .is_some_and(|t| matches!(t.status, TaskStatus::Reviewing | TaskStatus::Testing))
            {
                if line.reason == RunReason::Finished {
                    line.reason = RunReason::InReview;
                } else if shows_detail(line.reason) {
                    line.detail.clone_from(&run.state.status_reason);
                }
            } else {
                // Somebody looked at it since.
                (line.phase, line.reason) = (RunPhase::Done, RunReason::Finished);
            }
            return Ok(line);
        }
        if task.as_ref().is_some_and(|t| t.status.is_terminal()) && !run.status.is_terminal() {
            (line.phase, line.reason) = (RunPhase::Stopped, RunReason::TaskClosed);
            return Ok(line);
        }
        if line.reason == RunReason::FilesNotAllowed {
            let company = self.org.get_employee(run.employee_id).await?.company_id;
            let rules = self.org.get_company(company).await?.policy;
            if !rules.allows_tool(PERM_CHANGE_FILES) {
                line.reason = RunReason::FilesNotAllowedCompany;
            }
        }
        let wait = match (&task, line.reason) {
            (Some(_), RunReason::Approval) => self.dispatcher.launch_wait(run).await?,
            (None, RunReason::Approval) if !self.engine.approval_decided(run).await? => {
                LaunchWait::Unanswered
            }
            _ => LaunchWait::Answered,
        };
        let undecided = wait == LaunchWait::Unanswered;
        if undecided {
            let held = run.state.awaiting_approval.as_ref();
            line.approval_id = held.map(|a| a.approval_id.clone());
            line.tool = held.map(|a| a.tool.clone());
        } else if line.reason == RunReason::Approval {
            let reason = match wait {
                LaunchWait::NotAsked => RunReason::AskAgain,
                _ => RunReason::Decided,
            };
            (line.phase, line.reason) = (RunPhase::Stopped, reason);
        }
        if shows_detail(line.reason) {
            line.detail = run
                .state
                .status_reason
                .as_deref()
                .map(|r| r.strip_prefix(ORG_PAUSE_PREFIX).unwrap_or(r).to_string());
        }
        line.retry_at = run.state.retry_at.filter(|at| *at > aai_core::now());

        line.blocked_by = self.block_on(run, task.as_ref(), undecided).await?;
        if line.blocked_by.is_none() {
            line.keep_going = Some(if run.status.is_terminal() {
                KeepGoing::StartAgain
            } else {
                KeepGoing::Continue
            });
        }
        // The last attempt to drive it broke before the run could say why.
        if line.blocked_by != Some(KeepGoingBlock::NewerRun)
            && matches!(line.reason, RunReason::Interrupted | RunReason::Failed)
            && let Some(e) = run.task_id.and_then(|t| self.work_error(t))
        {
            line.reason = RunReason::WorkError;
            line.detail = Some(e.message);
        }
        Ok(line)
    }

    /// What holds the work back right now, the most basic obstacle first.
    async fn block_on(
        &self,
        run: &Run,
        task: Option<&Task>,
        undecided: bool,
    ) -> CoreResult<Option<KeepGoingBlock>> {
        use KeepGoingBlock as B;
        let Some(task) = task else {
            return Ok(Some(B::NoTask));
        };
        let newest = self.engine.store().list_for_task(task.id).await?;
        if newest.last().is_some_and(|r| r.id != run.id) {
            return Ok(Some(B::NewerRun));
        }
        let by_task = match task.status {
            TaskStatus::Completed | TaskStatus::Cancelled => Some(B::TaskClosed),
            TaskStatus::Paused => Some(B::TaskPaused),
            TaskStatus::Backlog
            | TaskStatus::Planned
            | TaskStatus::Reviewing
            | TaskStatus::Testing => Some(B::TaskMoved),
            _ => None,
        };
        if by_task.is_some() {
            return Ok(by_task);
        }
        let Some(assignee) = task.assignee else {
            return Ok(Some(B::NoAssignee));
        };
        if assignee != run.employee_id {
            return Ok(Some(B::Reassigned));
        }
        if self.is_stopped() {
            return Ok(Some(B::EmergencyStop));
        }
        if self.company_work_paused(task.company).await? {
            return Ok(Some(B::CompanyStopped));
        }
        // Start asks again and fails closed; here an unreadable pause is an error.
        if self.org.is_paused(assignee).await?.is_some() {
            return Ok(Some(B::OwnerPause));
        }
        if undecided {
            return Ok(Some(B::Approval));
        }
        if self.budget_spent(task.company, assignee).await? {
            return Ok(Some(B::Budget));
        }
        let at_once = self.org.wake_rules(assignee).await?.max_concurrent_runs as usize;
        let busy = self
            .work_running()
            .iter()
            .filter(|w| w.employee_id == Some(assignee))
            .count();
        Ok((busy >= at_once).then_some(B::Busy))
    }

    /// A cap over this employee is used up. The gate in front of the model
    /// call decides; this only reads, and opens no incident.
    pub(crate) async fn budget_spent(
        &self,
        company: CompanyId,
        employee: EmployeeId,
    ) -> CoreResult<bool> {
        let caps = self
            .budget
            .status(company, Some(employee))
            .await
            .map_err(|e| CoreError::Internal(format!("the budget could not be read: {e}")))?;
        Ok(caps.iter().any(|c| c.used() >= c.cap_units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_codes_become_plain_reasons() {
        for (code, want) in [
            (BUDGET_BLOCKED, (RunPhase::Stopped, RunReason::BudgetCap)),
            (
                BUDGET_CHECK_FAILED,
                (RunPhase::Stopped, RunReason::BudgetUnchecked),
            ),
            ("rate_limited", (RunPhase::Waiting, RunReason::ModelLimit)),
            (
                "quota_exhausted",
                (RunPhase::Waiting, RunReason::ModelLimit),
            ),
            ("auth", (RunPhase::Stopped, RunReason::ModelSignIn)),
            ("no_route", (RunPhase::Waiting, RunReason::NoModel)),
            (
                NO_TOKEN_LIMIT_SENT,
                (RunPhase::Stopped, RunReason::NoTokenLimitSent),
            ),
            ("server", (RunPhase::Stopped, RunReason::ModelError)),
            // A job's own spending limit refused the call: no AI was asked.
            (CALL_LIMITED, (RunPhase::Stopped, RunReason::BudgetCap)),
        ] {
            assert_eq!(model_reason(code), want, "{code}");
        }
    }
}
