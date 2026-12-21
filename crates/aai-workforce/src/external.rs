//! Employees staffed on an external agent CLI (Claude Code, Codex, ...).
//!
//! Such an employee's task is not driven by the engine. The dispatcher hands
//! it to the application's [`ExternalWork`], which launches the vendor's CLI
//! through its launch gate (permission, pauses, emergency stop, the owner's
//! approval on first use and per-repo trust), and maps the result back onto
//! the run and the task. The run record is kept as for any other run, so the
//! worker, the activity views and the pause and approval flows see it.
//!
//! What the CLI did is untrusted: a finished external run never completes
//! its task. The application decides what becomes of its changes (kept in
//! the worktree, or a prepared or opened pull request) and the task goes to
//! review.

use aai_core::CoreResult;
use aai_core::id::EmployeeId;
use aai_runtime::{Run, StopCause};
use aai_tasks::Task;
use async_trait::async_trait;
use chrono::{DateTime, Utc};

/// How one external launch ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ExternalOutcome {
    /// The CLI ran to the end. `summary` is already fenced as untrusted
    /// content. `success` is false when the CLI reported an error, timed
    /// out or was killed. `notice` is something the owner must know about
    /// work that ended well.
    Finished {
        summary: String,
        success: bool,
        notice: Option<Notice>,
    },
    /// The launch waits for a person's approval; retried once decided.
    NeedsApproval { reason: String },
    /// Not now: the login is at its concurrent-run cap, or the vendor said
    /// its usage limit is reached. Retried after `retry_at` when the CLI
    /// said when; otherwise with the worker's growing back-off.
    Later {
        reason: String,
        retry_at: Option<DateTime<Utc>>,
    },
    /// Refused (no permission, untrusted repository, no repository, the
    /// emergency stop, ...). Needs a person; not retried on its own.
    Denied { reason: String },
    /// A spending limit stopped it before the CLI started, or the limits
    /// could not be read (`unchecked`). Waits like a model call the budget
    /// gate stopped, and tries again after `retry_at` or the back-off.
    OverBudget {
        reason: String,
        retry_at: Option<DateTime<Utc>>,
        unchecked: bool,
    },
    /// A token limit applies and the CLI documents no way to hold a run to
    /// a number of tokens. Needs a person: not retried on its own.
    NoRunLimit { reason: String },
    /// The owner stopped it: it waits until they start it again.
    Stopped { reason: String },
    /// There is no place to work in until the owner settles `cause`.
    NoWorkPlace { reason: String, cause: StopCause },
    /// Not started, or it ended without doing what it wanted to do, because
    /// of `cause`. Needs a person; not retried on its own.
    Held { reason: String, cause: StopCause },
}

/// See [`ExternalOutcome::Finished`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub cause: StopCause,
    /// The files it is about; empty when it is about none.
    pub detail: String,
}

/// Implemented by the application over its external agent runner.
#[async_trait]
pub trait ExternalWork: Send + Sync {
    /// The external agent this employee is staffed on, if any.
    async fn staffed_on(&self, employee: EmployeeId) -> CoreResult<Option<String>>;

    /// Run the task once with that agent. `run` is the task's run record,
    /// whose id is stable across retries of the same work.
    async fn work(&self, task: &Task, run: &Run, agent: &str) -> CoreResult<ExternalOutcome>;

    /// While a run waits for a launch approval: where that question stands.
    async fn launch_wait(&self, task: &Task) -> CoreResult<LaunchWait>;
}

/// The question a held run waits for, as [`ExternalWork::launch_wait`] and
/// [`Dispatcher::launch_wait`](crate::Dispatcher::launch_wait) find it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchWait {
    /// Asked, and nobody has answered yet: starting would change nothing.
    Unanswered,
    /// A person said yes or no: the run can go on and find out which.
    Answered,
    /// There is no such question, for example because the program's settings
    /// changed. That is no answer: nothing goes on by itself, and only a
    /// person who starts the work has it asked again.
    NotAsked,
}
