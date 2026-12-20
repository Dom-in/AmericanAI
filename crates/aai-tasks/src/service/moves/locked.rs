//! The move itself, run under the company's board lock.

use super::*;

impl TaskService {
    pub(super) async fn move_locked(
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
                Err(e @ TaskError::PullRequestNotMerged { .. }) => {
                    return Ok(MoveOutcome::Refused(refuse(
                        MoveRefusalKind::PullRequestNotMerged,
                        Some(to),
                        format!("\"{}\" cannot be completed yet: {e}.", task.title),
                    )));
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
}
