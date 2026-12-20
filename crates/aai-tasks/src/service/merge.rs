//! "Done" waits for the merge.
//!
//! A task whose work went into a pull request is Completed only once that
//! pull request was merged (`check_completion` calls [`TaskService::blocking_pull_requests`]).
//! The owner can switch this off per project. A task that was accepted before
//! the merge stays in review and is completed by [`TaskService::follow_up_merge`]
//! when the merge is on record.

use super::TaskService;
use super::transitions::Transition;
use crate::actor::Actor;
use crate::error::TaskError;
use crate::merge_gate::{
    MergeCompletion, MergeFollowUp, MergeWait, TaskPrState, TaskPullRequest, unmerged,
};
use crate::model::{StatusReason, Task, TaskResult};
use crate::repo::review_key;
use crate::status::TaskStatus;
use aai_core::id::{CompanyId, ProjectId, TaskId};

fn names(pull_requests: &[TaskPullRequest]) -> String {
    pull_requests
        .iter()
        .map(|p| format!("{} #{}", p.repository, p.number))
        .collect::<Vec<_>>()
        .join(", ")
}

impl TaskService {
    /// Whether tasks of this project wait for the merge. On unless the owner
    /// switched it off.
    pub async fn project_requires_merge(&self, project: ProjectId) -> Result<bool, TaskError> {
        self.require_project(project).await?;
        Ok(self.merges().rule(project).await?.unwrap_or(true))
    }

    /// Change the rule. The owner's choice: refused to everyone else.
    pub async fn set_project_requires_merge(
        &self,
        project: ProjectId,
        required: bool,
    ) -> Result<(), TaskError> {
        if self.actor() != Actor::Owner {
            return Err(TaskError::NotAuthorised(
                "only the owner decides whether a project's tasks wait for the merge".into(),
            ));
        }
        self.require_project(project).await?;
        let _guard = self.lock().await;
        self.merges()
            .set_rule(project, required, self.now())
            .await?;
        Ok(())
    }

    /// Whether this task waits for the merge of its pull requests. A task
    /// without a project follows the default.
    pub async fn task_requires_merge(&self, task: &Task) -> Result<bool, TaskError> {
        match task.project {
            Some(project) => Ok(self.merges().rule(project).await?.unwrap_or(true)),
            None => Ok(true),
        }
    }

    /// Every pull request recorded for the task, oldest first.
    pub async fn task_pull_requests(&self, id: TaskId) -> Result<Vec<TaskPullRequest>, TaskError> {
        Ok(self.merges().pull_requests(id).await?)
    }

    /// The pull requests that keep the task from being completed.
    pub async fn blocking_pull_requests(
        &self,
        task: &Task,
    ) -> Result<Vec<TaskPullRequest>, TaskError> {
        if !self.task_requires_merge(task).await? {
            return Ok(Vec::new());
        }
        Ok(unmerged(&self.merges().pull_requests(task.id).await?))
    }

    /// Complete the task with `result`. When an open pull request is the only
    /// thing left, the result is stored and the task stays in (or moves to)
    /// review until the merge; every other gate refuses as usual. A pull
    /// request that was closed without merging is refused too: there is no
    /// merge to wait for.
    pub async fn complete_or_await_merge(
        &self,
        id: TaskId,
        result: TaskResult,
    ) -> Result<MergeCompletion, TaskError> {
        let _guard = self.lock().await;
        let request = Transition::to(TaskStatus::Completed).with_result(result.clone());
        // The merge is the last gate checked, so this error means the rest holds.
        let pull_requests = match self.transition_locked(id, request, "transition").await {
            Ok(outcome) => {
                self.merges().delete_wait(id).await?;
                return Ok(MergeCompletion::Done(outcome));
            }
            Err(TaskError::PullRequestNotMerged { pull_requests, .. })
                if pull_requests.iter().any(|p| p.state == TaskPrState::Open) =>
            {
                pull_requests
            }
            Err(e) => return Err(e),
        };
        let mut task = self.require_task(id).await?;
        self.take_result(&mut task, result)?;
        let reason = StatusReason::manual(format!(
            "Ready: done when {} is merged",
            names(&pull_requests)
        ));
        if task.status == TaskStatus::Reviewing {
            task.status_reason = Some(reason);
            task.updated_at = self.now();
            self.save_task(&task).await?;
        } else {
            self.set_status(
                &mut task,
                TaskStatus::Reviewing,
                Some(reason),
                "await_merge",
            )
            .await?;
        }
        self.merges()
            .put_wait(
                id,
                &review_key(task.status_changed_at),
                self.actor(),
                self.now(),
            )
            .await?;
        Ok(MergeCompletion::AwaitingMerge {
            task,
            pull_requests,
        })
    }

    /// Accepted tasks that only wait for a merge, longest waiting first.
    pub async fn merge_waits(
        &self,
        company: Option<CompanyId>,
    ) -> Result<Vec<MergeWait>, TaskError> {
        Ok(self.merges().current_waits(company).await?)
    }

    /// Tasks [`Self::follow_up_merge`] has something to do for.
    pub async fn merge_follow_ups(&self) -> Result<Vec<TaskId>, TaskError> {
        Ok(self
            .merges()
            .all_waits()
            .await?
            .into_iter()
            .map(|w| w.wait.task)
            .collect())
    }

    /// Complete a waiting task if its pull request is now merged (or the
    /// owner switched the rule off). The acceptance counts only for the
    /// review it was given in: a task that was sent back, paused or otherwise
    /// moved since then has to be accepted again.
    pub async fn follow_up_merge(&self, id: TaskId) -> Result<MergeFollowUp, TaskError> {
        let _guard = self.lock().await;
        let Some(row) = self.merges().wait(id).await? else {
            return Ok(MergeFollowUp::NotWaiting);
        };
        let task = self.require_task(id).await?;
        if task.status != TaskStatus::Reviewing
            || review_key(task.status_changed_at) != row.review_since
        {
            self.merges().delete_wait(id).await?;
            return Ok(MergeFollowUp::NotWaiting);
        }
        let merged: Vec<TaskPullRequest> = self
            .merges()
            .pull_requests(id)
            .await?
            .into_iter()
            .filter(|p| p.state == TaskPrState::Merged)
            .collect();
        let why = if merged.is_empty() {
            "This project does not wait for the merge".to_string()
        } else {
            format!("{} was merged", names(&merged))
        };
        let request = Transition::to(TaskStatus::Completed).with_reason(why);
        let refused = match self.transition_locked(id, request, "merged").await {
            Ok(outcome) => {
                self.merges().delete_wait(id).await?;
                return Ok(MergeFollowUp::Completed {
                    outcome,
                    accepted_by: row.wait.accepted_by,
                });
            }
            Err(TaskError::PullRequestNotMerged { pull_requests, .. })
                if pull_requests.iter().any(|p| p.state == TaskPrState::Open) =>
            {
                return Ok(MergeFollowUp::StillWaiting);
            }
            Err(e @ TaskError::Storage(_)) => return Err(e),
            // Closed without merging, or the task changed (a new criterion, a
            // new subtask): the owner decides again.
            Err(e) => e,
        };
        let reason = refused.to_string();
        let mut task = self.require_task(id).await?;
        task.status_reason = Some(StatusReason::manual(reason.clone()));
        task.updated_at = self.now();
        self.save_task(&task).await?;
        self.merges().delete_wait(id).await?;
        Ok(MergeFollowUp::BackToReview { task, reason })
    }
}
