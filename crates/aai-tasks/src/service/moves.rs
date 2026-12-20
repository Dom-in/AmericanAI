//! Manual moves from a Kanban board, and manual ordering.
//!
//! A board move is a request, not a write: it goes through the same state
//! machine and gates as every other transition. What differs is the answer.
//! A rule that says no comes back as a [`MoveRefusal`] the UI can show (with
//! the blocking tasks or missing evidence attached), and a move that would
//! pull a task out from under a working agent comes back as
//! [`MoveOutcome::RequiresInterrupt`] instead of being applied.

use super::TaskService;
use super::tasks::{task_payload, with as merge};
use super::transitions::{StatusChange, Transition};
use crate::actor::Actor;
use crate::board::{ColumnKey, column_of, normalize_phase};
use crate::error::TaskError;
use crate::ids::CustomStatusId;
use crate::model::{Task, TaskSummary};
use crate::repo::RANK_STEP;
use crate::status::TaskStatus;
use crate::verification::UnverifiedCriterion;
use aai_core::EventKind;
use aai_core::id::{EmployeeId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod locked;
mod placement;

/// Why a board move was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveRefusalKind {
    /// The state machine has no such transition; `allowed` lists the ones it has.
    InvalidTransition,
    /// The task is Completed or Cancelled and can never move again.
    Terminal,
    /// Dependencies are incomplete; see `blocking_tasks`.
    DependenciesIncomplete,
    /// Acceptance criteria lack passing evidence; see `unverified_criteria`.
    UnverifiedCriteria,
    /// Subtasks are still open; see `open_subtasks`.
    OpenSubtasks,
    /// The task's pull request is not merged yet.
    PullRequestNotMerged,
    /// The target status needs an assignee and the task has none.
    NeedsAssignee,
    /// The stored result records a failure or failing tests, so it cannot complete.
    FailedResult,
    /// The task is paused: it can only be resumed (moved back to the column
    /// it was paused from) or cancelled.
    Paused,
    /// The requested column does not exist for this company.
    UnknownColumn,
    /// Another rule refused; `message` says which.
    Other,
}

/// A refused move, in a form meant to be shown to the person who tried it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRefusal {
    pub kind: MoveRefusalKind,
    /// A complete sentence explaining the refusal.
    pub message: String,
    pub task: TaskId,
    pub from: TaskStatus,
    /// The core status the requested column maps to, when the column exists.
    pub to: Option<TaskStatus>,
    /// The core statuses the task could move to from where it is.
    pub allowed: Vec<TaskStatus>,
    /// The incomplete dependencies standing in the way.
    pub blocking_tasks: Vec<TaskSummary>,
    pub unverified_criteria: Vec<UnverifiedCriterion>,
    pub open_subtasks: Vec<TaskSummary>,
    /// Who could lift the obstacle, when authority can (a dependency override).
    pub required_role: Option<String>,
}

/// The answer to a board move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MoveOutcome {
    /// The move was applied.
    Moved {
        task: Task,
        /// Status changes to other tasks that it set in motion.
        side_effects: Vec<StatusChange>,
    },
    /// The task is already in that column; nothing was written.
    Unchanged { task: Task },
    /// The move is valid but the task is being worked on and the move would
    /// take it out of active work. Nothing was written. Pause the assignee's
    /// run, then call `confirm_move` with the same arguments.
    RequiresInterrupt {
        task: TaskId,
        assignee: Option<EmployeeId>,
        from: TaskStatus,
        requested: ColumnKey,
    },
    /// A rule said no. Nothing was written.
    Refused(MoveRefusal),
}

impl MoveOutcome {
    pub fn is_moved(&self) -> bool {
        matches!(self, MoveOutcome::Moved { .. })
    }

    pub fn refusal(&self) -> Option<&MoveRefusal> {
        match self {
            MoveOutcome::Refused(r) => Some(r),
            _ => None,
        }
    }
}

/// Where to put a task in the manual order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "position", content = "task", rename_all = "snake_case")]
pub enum Placement {
    /// Immediately before the given task.
    Before(TaskId),
    /// Immediately after the given task.
    After(TaskId),
    /// Before every other task of the company.
    Top,
    /// After every other task of the company.
    Bottom,
}

/// A resolved board column: the core status and the presentation that goes with it.
struct Target {
    status: TaskStatus,
    phase: Option<String>,
    custom: Option<CustomStatusId>,
    name: String,
}

impl TaskService {
    /// Move a task to a board column on behalf of `actor`.
    ///
    /// The move is validated through the state machine and every gate of
    /// [`TaskService::transition`]; nothing is weakened for manual moves.
    /// Rule violations come back as [`MoveOutcome::Refused`] (an `Err` is
    /// reserved for missing tasks and storage failures). If the task is being
    /// worked on (InProgress, Reviewing or Testing, with an assignee) and the
    /// target column is not a work status, the validated move is *not*
    /// applied: [`MoveOutcome::RequiresInterrupt`] is returned so the
    /// application can stop the agent's run first and then call
    /// [`TaskService::confirm_move`].
    ///
    /// Column semantics: a core column transitions to that status; a phase
    /// column means InProgress with that phase; a custom column means its
    /// `maps_to` status with the custom column recorded. Moving to Waiting,
    /// Blocked, Failed or Cancelled records a manual reason naming the actor
    /// (so the engine will not lift a hand-placed hold); moving to Paused
    /// places a single-task hold; moving a paused task back to the column it
    /// was paused from resumes it.
    pub async fn move_task(
        &self,
        task: TaskId,
        to_column: ColumnKey,
        actor: Actor,
    ) -> Result<MoveOutcome, TaskError> {
        let svc = self.acting_as(actor);
        let _guard = svc.lock().await;
        svc.move_locked(task, to_column, false).await
    }

    /// Apply a move that [`TaskService::move_task`] answered with
    /// `RequiresInterrupt`, after the worker's run has been paused. The move
    /// is validated again from scratch; only the interrupt check is skipped.
    pub async fn confirm_move(
        &self,
        task: TaskId,
        to_column: ColumnKey,
        actor: Actor,
    ) -> Result<MoveOutcome, TaskError> {
        let svc = self.acting_as(actor);
        let _guard = svc.lock().await;
        svc.move_locked(task, to_column, true).await
    }
}
