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

    async fn move_locked(
        &self,
        id: TaskId,
        requested: ColumnKey,
        interrupt_confirmed: bool,
    ) -> Result<MoveOutcome, TaskError> {
        let task = self.require_task(id).await?;
        let from = task.status;
        let refuse = |kind: MoveRefusalKind, to: Option<TaskStatus>, message: String| MoveRefusal {
            kind,
            message,
            task: id,
            from,
            to,
            allowed: from.allowed_next().to_vec(),
            blocking_tasks: Vec::new(),
            unverified_criteria: Vec::new(),
            open_subtasks: Vec::new(),
            required_role: None,
        };
        let Some(target) = self.resolve_column(&task, &requested).await? else {
            return Ok(MoveOutcome::Refused(refuse(
                MoveRefusalKind::UnknownColumn,
                None,
                format!("There is no such column on this company's board ({requested})."),
            )));
        };
        let to = target.status;
        if to == from {
            self.contributor(&task, "move")?;
        } else {
            self.check_status_change(&task, to)?;
        }

        if to == from {
            let same_place = task.custom_status == target.custom
                && (from != TaskStatus::InProgress || task.phase == target.phase);
            if same_place {
                return Ok(MoveOutcome::Unchanged { task });
            }
            // Same core status, different presentation: no rule is involved.
            let task = self.place(task, &target, true).await?;
            return Ok(MoveOutcome::Moved {
                task,
                side_effects: Vec::new(),
            });
        }

        if from == TaskStatus::Paused && to != TaskStatus::Cancelled {
            let remembered = task.pause.as_ref().map(|p| p.from);
            if remembered != Some(to) {
                let back = remembered.map_or_else(String::new, |s| format!(" ({s})"));
                return Ok(MoveOutcome::Refused(refuse(
                    MoveRefusalKind::Paused,
                    Some(to),
                    format!(
                        "\"{}\" is paused. Resume it by moving it back to the column it was paused from{back}, or cancel it.",
                        task.title
                    ),
                )));
            }
            let mut task = task;
            self.release(&mut task).await?;
            let task = if task.status == to {
                self.place(task, &target, false).await?
            } else {
                task
            };
            return Ok(MoveOutcome::Moved {
                task,
                side_effects: Vec::new(),
            });
        }

        if !from.can_transition_to(to) {
            let (kind, message) = if from.is_terminal() {
                (
                    MoveRefusalKind::Terminal,
                    format!("\"{}\" is {from} and can no longer be moved.", task.title),
                )
            } else {
                (
                    MoveRefusalKind::InvalidTransition,
                    format!(
                        "A task cannot move from {from} to {to}. From {from} it can go to: {}.",
                        from.allowed_next()
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            };
            return Ok(MoveOutcome::Refused(refuse(kind, Some(to), message)));
        }

        // Dry run of the gates, so a refusal never costs an interrupted agent.
        if to != TaskStatus::Paused {
            if matches!(to, TaskStatus::Assigned | TaskStatus::InProgress)
                && task.assignee.is_none()
                && self.incomplete_dependencies(id).await?.is_empty()
            {
                return Ok(MoveOutcome::Refused(refuse(
                    MoveRefusalKind::NeedsAssignee,
                    Some(to),
                    format!(
                        "\"{}\" needs an assignee before it can be {to}. Assign it first.",
                        task.title
                    ),
                )));
            }
            if to == TaskStatus::Completed
                && let Some(result) = &task.result
            {
                let problem = match (&result.failure, &result.test_results) {
                    (Some(f), _) => Some(format!("its result records a failure ({})", f.message)),
                    (None, Some(t)) if t.failed > 0 => {
                        Some(format!("its result reports {} failing test(s)", t.failed))
                    }
                    _ => None,
                };
                if let Some(problem) = problem {
                    return Ok(MoveOutcome::Refused(refuse(
                        MoveRefusalKind::FailedResult,
                        Some(to),
                        format!("\"{}\" cannot be completed: {problem}.", task.title),
                    )));
                }
            }
            match self.check_gates(&task, to, true).await {
                Ok(()) => {}
                Err(TaskError::DependenciesIncomplete { blocking, .. }) => {
                    let blocking_tasks: Vec<TaskSummary> = self
                        .load_tasks(blocking)
                        .await?
                        .iter()
                        .map(TaskSummary::from)
                        .collect();
                    let mut refusal = refuse(
                        MoveRefusalKind::DependenciesIncomplete,
                        Some(to),
                        format!(
                            "\"{}\" cannot be {to} yet: it depends on {} unfinished task(s): {}.",
                            task.title,
                            blocking_tasks.len(),
                            blocking_tasks
                                .iter()
                                .map(|t| format!("\"{}\" ({})", t.title, t.status))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                    refusal.blocking_tasks = blocking_tasks;
                    refusal.required_role = Some(
                        "the owner, or a manager with authority to override dependencies"
                            .to_string(),
                    );
                    return Ok(MoveOutcome::Refused(refusal));
                }
                Err(TaskError::UnverifiedCriteria { unverified, .. }) => {
                    let mut refusal = refuse(
                        MoveRefusalKind::UnverifiedCriteria,
                        Some(to),
                        format!(
                            "\"{}\" cannot be completed: {} of its {} acceptance criteria are not verified by passing evidence.",
                            task.title,
                            unverified.len(),
                            task.spec.acceptance_criteria.len()
                        ),
                    );
                    refusal.unverified_criteria = unverified;
                    return Ok(MoveOutcome::Refused(refusal));
                }
                Err(TaskError::OpenSubtasks { open, .. }) => {
                    let open_subtasks: Vec<TaskSummary> = self
                        .load_tasks(open)
                        .await?
                        .iter()
                        .map(TaskSummary::from)
                        .collect();
                    let mut refusal = refuse(
                        MoveRefusalKind::OpenSubtasks,
                        Some(to),
                        format!(
                            "\"{}\" cannot be completed: {} subtask(s) are still open.",
                            task.title,
                            open_subtasks.len()
                        ),
                    );
                    refusal.open_subtasks = open_subtasks;
                    return Ok(MoveOutcome::Refused(refusal));
                }
                Err(e @ (TaskError::Invalid(_) | TaskError::Conflict(_))) => {
                    return Ok(MoveOutcome::Refused(refuse(
                        MoveRefusalKind::Other,
                        Some(to),
                        e.to_string(),
                    )));
                }
                Err(other) => return Err(other),
            }
        }

        if !interrupt_confirmed && from.is_work() && !to.is_work() && task.assignee.is_some() {
            return Ok(MoveOutcome::RequiresInterrupt {
                task: id,
                assignee: task.assignee,
                from,
                requested,
            });
        }

        let mut request = Transition::to(to);
        if matches!(
            to,
            TaskStatus::Waiting
                | TaskStatus::Blocked
                | TaskStatus::Failed
                | TaskStatus::Cancelled
                | TaskStatus::Paused
        ) {
            request = request.with_reason(format!(
                "Moved to {} on the board by {}",
                target.name,
                self.actor()
            ));
        }
        let outcome = self.transition_locked(id, request, "board_move").await?;
        // Ready on an owned task lands on Assigned: only dress the task in the
        // column's presentation if it really arrived at the column's status.
        let task =
            if outcome.task.status == to && (target.phase.is_some() || target.custom.is_some()) {
                self.place(outcome.task, &target, false).await?
            } else {
                outcome.task
            };
        Ok(MoveOutcome::Moved {
            task,
            side_effects: outcome.side_effects,
        })
    }

    /// Give a task the presentation of a column whose core status it already has.
    async fn place(
        &self,
        mut task: Task,
        target: &Target,
        announce: bool,
    ) -> Result<Task, TaskError> {
        task.phase = if task.status == TaskStatus::InProgress {
            target.phase.clone()
        } else {
            None
        };
        task.custom_status = target.custom;
        task.updated_at = self.now();
        self.save_task(&task).await?;
        if announce {
            self.publish(
                EventKind::TaskUpdated,
                format!("Task \"{}\" moved to {} on the board", task.title, target.name),
                merge(
                    task_payload(&task),
                    json!({"change": "board_column", "column": column_of(&task), "phase": task.phase}),
                ),
            );
        }
        Ok(task)
    }

    /// What a column key means for this task's company, or `None` if there is no such column.
    async fn resolve_column(
        &self,
        task: &Task,
        key: &ColumnKey,
    ) -> Result<Option<Target>, TaskError> {
        Ok(match key {
            ColumnKey::Core(status) => Some(Target {
                status: *status,
                phase: None,
                custom: None,
                name: status.to_string(),
            }),
            ColumnKey::Phase(label) => normalize_phase(label).map(|phase| Target {
                status: TaskStatus::InProgress,
                name: phase.clone(),
                phase: Some(phase),
                custom: None,
            }),
            ColumnKey::Custom(id) => self
                .board_repo()
                .get_status(*id)
                .await?
                .filter(|c| c.company == task.company)
                .map(|c| Target {
                    status: c.maps_to,
                    phase: None,
                    custom: Some(c.id),
                    name: c.name,
                }),
        })
    }

    /// Change a task's place in the company's manual order.
    ///
    /// The order is one sequence per company (`Task::rank`, lower first), so
    /// a board column, a milestone or any filtered list is that sequence
    /// filtered: placing a task before another puts it before that task in
    /// every view. Ranks are integers with gaps; when a gap is used up the
    /// company's ranks are respaced, which changes numbers but never order.
    pub async fn reorder(&self, task: TaskId, placement: Placement) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        let company = t.company;
        if self.tasks().has_rank_ties(company).await? {
            self.tasks().renumber_ranks(company).await?;
        }
        let mut attempts = 0;
        let rank = loop {
            attempts += 1;
            let found = match placement {
                Placement::Top => Some(
                    self.tasks()
                        .min_rank(company)
                        .await?
                        .saturating_sub(RANK_STEP),
                ),
                Placement::Bottom => Some(
                    self.tasks()
                        .max_rank(company)
                        .await?
                        .saturating_add(RANK_STEP),
                ),
                Placement::Before(other) | Placement::After(other) => {
                    if other == task {
                        return Err(TaskError::invalid(
                            "a task cannot be placed relative to itself",
                        ));
                    }
                    let anchor = self.require_task(other).await?;
                    if anchor.company != company {
                        return Err(TaskError::CrossCompany(format!(
                            "task {other} belongs to another company"
                        )));
                    }
                    let below = matches!(placement, Placement::Before(_));
                    let neighbour = self
                        .tasks()
                        .neighbour_rank(company, anchor.rank, below, task)
                        .await?;
                    match neighbour {
                        None if below => Some(anchor.rank.saturating_sub(RANK_STEP)),
                        None => Some(anchor.rank.saturating_add(RANK_STEP)),
                        Some(n) => {
                            let (low, high) = if below {
                                (n, anchor.rank)
                            } else {
                                (anchor.rank, n)
                            };
                            (high - low >= 2).then(|| low + (high - low) / 2)
                        }
                    }
                }
            };
            match found {
                Some(rank) => break rank,
                None if attempts < 2 => self.tasks().renumber_ranks(company).await?,
                None => {
                    return Err(TaskError::Conflict(
                        "could not find room in the task order after respacing it".to_string(),
                    ));
                }
            }
        };
        if !self.tasks().set_rank(task, rank).await? {
            return Err(TaskError::not_found("task", task));
        }
        t = self.require_task(task).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Task \"{}\" reordered", t.title),
            merge(
                task_payload(&t),
                json!({"change": "reordered", "placement": placement, "rank": rank}),
            ),
        );
        Ok(t)
    }
}
