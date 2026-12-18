//! Placing a task within a column, resolving columns, and reordering.

use super::*;

impl TaskService {
    /// Give a task the presentation of a column whose core status it already has.
    pub(super) async fn place(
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
    pub(super) async fn resolve_column(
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
