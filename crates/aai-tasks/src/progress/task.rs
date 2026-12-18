//! Progress of a single task, measured from its own state or its children.

use super::*;

/// How a single task's progress was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskProgressBasis {
    /// From the status alone: 100 when Completed, otherwise 0.
    Status,
    /// From the task's non-cancelled subtasks.
    Subtasks,
    /// From the share of acceptance criteria verified by passing evidence.
    Criteria,
}

/// Measured progress of one task. Derived from stored state every time; no
/// caller can set it. The worker's own words travel separately in
/// `self_reported_note` and take no part in the number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskProgress {
    pub task: TaskId,
    /// 0.0 ..= 100.0, or `None` for a cancelled task (nothing to measure).
    pub percent: Option<f64>,
    pub basis: TaskProgressBasis,
    /// Units done and in total according to `basis`: completed subtasks of
    /// live subtasks, verified criteria of criteria, or 0/1 of 1 for `Status`.
    pub done: usize,
    pub total: usize,
    /// What the worker last said about its progress. A claim, not a measurement.
    pub self_reported_note: Option<ProgressNote>,
}

/// The progress rule for a single task, in order:
///
/// 1. Cancelled => `None`. Completed => 100 (`Status`).
/// 2. It has non-cancelled subtasks => the mean of their progress, computed
///    recursively by this same rule (`Subtasks`).
/// 3. It has acceptance criteria => verified criteria / criteria, capped at
///    99 because only the Completed status means done (`Criteria`).
/// 4. Otherwise => 0 (`Status`): with no subtasks and no criteria there is
///    nothing to measure before completion, and a number is not invented.
///
/// `children` maps a task id to its direct subtasks.
pub fn compute_task_progress(task: &Task, children: &HashMap<TaskId, Vec<&Task>>) -> TaskProgress {
    let note = task.progress_note.clone();
    let status_only = |percent: Option<f64>, done: usize| TaskProgress {
        task: task.id,
        percent,
        basis: TaskProgressBasis::Status,
        done,
        total: 1,
        self_reported_note: note.clone(),
    };
    match task.status {
        TaskStatus::Cancelled => return status_only(None, 0),
        TaskStatus::Completed => return status_only(Some(100.0), 1),
        _ => {}
    }
    let live: Vec<&Task> = children
        .get(&task.id)
        .into_iter()
        .flatten()
        .copied()
        .filter(|c| c.status != TaskStatus::Cancelled)
        .collect();
    if !live.is_empty() {
        let sum: f64 = live
            .iter()
            .map(|c| compute_task_progress(c, children).percent.unwrap_or(0.0))
            .sum();
        return TaskProgress {
            task: task.id,
            percent: Some((sum / live.len() as f64).clamp(0.0, 100.0)),
            basis: TaskProgressBasis::Subtasks,
            done: live
                .iter()
                .filter(|c| c.status == TaskStatus::Completed)
                .count(),
            total: live.len(),
            self_reported_note: note,
        };
    }
    let total = task.spec.acceptance_criteria.len();
    if total > 0 {
        let unverified = verification::unverified_criteria(&task.spec, task.result.as_ref()).len();
        let done = total - unverified;
        return TaskProgress {
            task: task.id,
            percent: Some((done as f64 / total as f64 * 100.0).min(99.0)),
            basis: TaskProgressBasis::Criteria,
            done,
            total,
            self_reported_note: note,
        };
    }
    status_only(Some(0.0), 0)
}
