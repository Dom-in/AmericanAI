//! "Done" waits for the merge: the types behind the pull-request gate on
//! completion (see `TaskService::complete_or_await_merge`).
//!
//! Which pull requests a task has, and their state, is read from `git_trace`.
//! `aai-git` writes those rows from the hosting service's answers; nothing an
//! employee or a model says reaches them.

use crate::actor::Actor;
use crate::model::Task;
use crate::service::TransitionOutcome;
use aai_core::id::TaskId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPrState {
    Open,
    Merged,
    /// Closed without being merged.
    Closed,
}

/// A pull request that carries a task's work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPullRequest {
    /// The `git_trace` record.
    pub trace_id: String,
    /// `owner/name`.
    pub repository: String,
    pub number: u64,
    pub url: Option<String>,
    pub state: TaskPrState,
    pub merged_at: Option<DateTime<Utc>>,
    /// When the hosting service was last asked, if it was.
    pub last_checked_at: Option<DateTime<Utc>>,
    /// Why the last check failed, if it did.
    pub last_error: Option<String>,
}

impl fmt::Display for TaskPullRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.state {
            TaskPrState::Open => "open",
            TaskPrState::Merged => "merged",
            TaskPrState::Closed => "closed without merging",
        };
        write!(f, "{} #{} ({state})", self.repository, self.number)
    }
}

/// The pull requests standing between a task and "done": every open one, or,
/// when none is open and none was ever merged, the closed ones. Empty when
/// the task has no pull request, or at least one merged and none open.
pub fn unmerged(pull_requests: &[TaskPullRequest]) -> Vec<TaskPullRequest> {
    let with = |state| {
        pull_requests
            .iter()
            .filter(|p| p.state == state)
            .cloned()
            .collect::<Vec<_>>()
    };
    let open = with(TaskPrState::Open);
    if !open.is_empty() || !with(TaskPrState::Merged).is_empty() {
        return open;
    }
    with(TaskPrState::Closed)
}

/// A task that was accepted and only waits for its pull request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeWait {
    pub task: TaskId,
    /// Who accepted the work: the owner, a manager, or the system when the
    /// task has no acceptance criteria to verify.
    pub accepted_by: Actor,
    pub since: DateTime<Utc>,
}

/// What became of a request to complete a task.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeCompletion {
    Done(TransitionOutcome),
    /// Everything else holds; the task stays in review until the merge.
    AwaitingMerge {
        task: Task,
        pull_requests: Vec<TaskPullRequest>,
    },
}

impl MergeCompletion {
    pub fn into_task(self) -> Task {
        match self {
            Self::Done(o) => o.task,
            Self::AwaitingMerge { task, .. } => task,
        }
    }
}

/// What following up a waiting task did.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeFollowUp {
    /// The task was not waiting (any more).
    NotWaiting,
    StillWaiting,
    Completed {
        outcome: TransitionOutcome,
        accepted_by: Actor,
    },
    /// It can no longer complete by itself; it is back in the review list.
    BackToReview {
        task: Task,
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u64, state: TaskPrState) -> TaskPullRequest {
        TaskPullRequest {
            trace_id: number.to_string(),
            repository: "acme/widgets".into(),
            number,
            url: None,
            state,
            merged_at: None,
            last_checked_at: None,
            last_error: None,
        }
    }

    #[test]
    fn what_stands_in_the_way() {
        use TaskPrState::*;
        let numbers =
            |prs: &[TaskPullRequest]| unmerged(prs).iter().map(|p| p.number).collect::<Vec<_>>();
        assert!(
            numbers(&[]).is_empty(),
            "no pull request, nothing to wait for"
        );
        assert!(numbers(&[pr(1, Merged)]).is_empty());
        assert_eq!(numbers(&[pr(1, Open)]), [1]);
        assert_eq!(numbers(&[pr(1, Merged), pr(2, Open)]), [2]);
        assert!(numbers(&[pr(1, Closed), pr(2, Merged)]).is_empty());
        assert_eq!(numbers(&[pr(1, Closed)]), [1], "closed is not merged");
        assert_eq!(numbers(&[pr(1, Closed), pr(2, Open)]), [2]);
    }
}
