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
    /// The vendor said this agent's usage limit is reached, before the start
    /// or during the run. Waits like [`Self::Later`] unless the owner chose a
    /// backup for the employee ([`ExternalWork::backup`]).
    AtLimit {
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

    /// `agent` reached its usage limit on `run` (until `until`, when the
    /// vendor said): the backup that carries on now, if the owner chose to
    /// hand over and one of theirs is usable. Never another account or login
    /// of `agent`'s vendor. Agent apps in `tried` reached their own limit
    /// just now and are skipped. `None`: the task waits for the reset.
    async fn backup(
        &self,
        _task: &Task,
        _run: &Run,
        _agent: &str,
        _until: Option<DateTime<Utc>>,
        _tried: &[String],
    ) -> CoreResult<Option<Handover>> {
        Ok(None)
    }

    /// The run in hand is the engine's with the backup `handover` named, held
    /// in the middle of its work (a tool call that waits for a person).
    async fn holding_backup(&self, _run: &Run) -> CoreResult<Option<Handover>> {
        Ok(None)
    }

    /// The backup recorded as carrying `run` on does not do the work after
    /// all (it reached its own limit, could not be started, or the employee
    /// left the agent app): the record of it ends, audited and told, so the
    /// task does not name someone who is not working. `why`: in a sentence.
    /// Returns what the task's record says about it, when there was one.
    async fn backup_ended(&self, _task: &Task, _run: &Run, _why: &str) -> Option<String> {
        None
    }

    /// An AI model carried `run` on for `agent` and finished: what became of
    /// the changes in the task's folder, in a sentence for the task.
    async fn backup_finished(&self, _task: &Task, _run: &Run, _agent: &str) -> Option<String> {
        None
    }
}

/// Who carries a task on while the agent it belongs to is at its limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Handover {
    pub to: HandoverTo,
    /// For the agent that carries on, as data: who stopped and why.
    pub note: String,
    /// For the run's record: who works now and until when.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HandoverTo {
    /// Another vendor's agent app, by its id.
    App(String),
    /// A model the engine runs, held to this model policy
    /// (`AgentModelPolicy` as JSON), its tools confined to `folder`, the
    /// task's own.
    Model {
        policy: serde_json::Value,
        folder: std::path::PathBuf,
    },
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
