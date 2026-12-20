//! "Done" waits for the merge.
//!
//! The rule itself is in the task engine (`aai_tasks`, `service::merge`): a
//! task with a pull request cannot be completed before the merge, whoever
//! asks. This module keeps the facts fresh and finishes what was accepted:
//!
//! - It asks the hosting service what became of the pull requests of
//!   unfinished tasks, read-only, a few per tick, backing off on errors and
//!   rate limits. No employee or model has a say in the answer.
//! - Work the owner accepted before the merge is completed when the merge is
//!   on record. A pull request closed without merging puts the task back in
//!   the review list, with a notification.
//! - The owner can switch the rule off per project (audited).
//!
//! During the emergency stop nothing is fetched and nothing is completed.

mod store;

use crate::{AppCore, Readable};
use aai_comms::{EntityRefs, NewNotification, NotificationKind, Severity};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::pr::TracePrState;
use aai_git::{GitError, TraceId};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{MergeFollowUp, MergeWait, TaskPrState, TaskPullRequest, unmerged_pull_requests};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::HashSet;

/// Pull requests looked at per tick (one request each).
const MAX_CHECKS_PER_TICK: u32 = 20;

/// When to look again after a successful check.
fn next_check(state: Option<TracePrState>) -> Duration {
    match state {
        Some(TracePrState::Open) => Duration::minutes(3),
        // Nobody may ever open a prepared pull request, and a closed one is rarely reopened.
        _ => Duration::minutes(15),
    }
}

/// Where a task stands with its pull requests.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskMergeStatus {
    pub task_id: TaskId,
    /// Whether this task waits for the merge (the project's rule).
    pub required: bool,
    pub pull_requests: Vec<TaskPullRequest>,
    /// Accepted; completes by itself when the pull request is merged.
    pub waiting_since: Option<DateTime<Utc>>,
    /// Pull requests that keep the task from being done.
    pub blocking: usize,
}

/// An accepted task that only waits for a merge.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MergeWaitView {
    pub task_id: TaskId,
    pub title: String,
    pub company_id: CompanyId,
    pub since: DateTime<Utc>,
    /// The open pull requests it waits for.
    pub pull_requests: Vec<TaskPullRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProjectMergeRule {
    pub project_id: ProjectId,
    /// Tasks with a pull request are done only once it is merged.
    pub required: bool,
}

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeTick {
    pub checked: usize,
    pub failed: usize,
    pub completed: Vec<TaskId>,
    pub back_to_review: Vec<TaskId>,
}

impl AppCore {
    fn pr_checks(&self) -> store::PrChecks {
        store::PrChecks::new(self.db.pool().clone())
    }

    // ---- reads ------------------------------------------------------------

    pub async fn task_merge_status(&self, id: TaskId) -> CoreResult<TaskMergeStatus> {
        let task = self.tasks.get_task(id).await?;
        let required = self.tasks.task_requires_merge(&task).await?;
        let pull_requests = self.tasks.task_pull_requests(id).await?;
        let waiting_since = self
            .tasks
            .merge_waits(Some(task.company))
            .await?
            .into_iter()
            .find(|w| w.task == id)
            .map(|w| w.since);
        Ok(TaskMergeStatus {
            task_id: id,
            required,
            blocking: if required {
                unmerged_pull_requests(&pull_requests).len()
            } else {
                0
            },
            pull_requests,
            waiting_since,
        })
    }

    /// Accepted work that only waits for a merge, longest waiting first.
    pub async fn merge_waits(&self, company: Option<CompanyId>) -> CoreResult<Vec<MergeWaitView>> {
        let mut out = Vec::new();
        for MergeWait { task, since, .. } in self.tasks.merge_waits(company).await? {
            let t = self.tasks.get_task(task).await?;
            let pull_requests = self
                .tasks
                .task_pull_requests(task)
                .await?
                .into_iter()
                .filter(|p| p.state == TaskPrState::Open)
                .collect();
            out.push(MergeWaitView {
                task_id: task,
                title: t.title,
                company_id: t.company,
                since,
                pull_requests,
            });
        }
        Ok(out)
    }

    /// [`AppCore::merge_waits`] in the companies `actor` may view.
    pub async fn merge_waits_for(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<MergeWaitView>> {
        let mut scope = self.read_scope(actor, Action::TaskView);
        let mut shown = Vec::new();
        for wait in self.merge_waits(company).await? {
            if scope.shows(Some(wait.company_id)).await? {
                shown.push(wait);
            }
        }
        Ok(shown)
    }

    /// Tasks the review list leaves out: they were accepted already.
    pub(crate) async fn accepted_awaiting_merge(
        &self,
        company: Option<CompanyId>,
    ) -> CoreResult<HashSet<TaskId>> {
        Ok(self
            .tasks
            .merge_waits(company)
            .await?
            .into_iter()
            .map(|w| w.task)
            .collect())
    }

    // ---- the owner's rule ---------------------------------------------------

    pub async fn project_merge_rule(&self, project: ProjectId) -> CoreResult<ProjectMergeRule> {
        Ok(ProjectMergeRule {
            project_id: project,
            required: self.tasks.project_requires_merge(project).await?,
        })
    }

    /// Switch the rule for one project. A signed-in person with the settings
    /// permission only; on the audit trail before it changes. Switching it
    /// off completes accepted work that was waiting (on the next tick).
    pub async fn project_merge_rule_set(
        &self,
        actor: &Actor,
        project: ProjectId,
        required: bool,
    ) -> CoreResult<ProjectMergeRule> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person decides whether tasks wait for the merge".into(),
            ));
        }
        let company = self.tasks.get_project(project).await?.company;
        let before = self.tasks.project_requires_merge(project).await?;
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &Resource::Company(company),
                json!({
                    "setting": "done_needs_merge",
                    "project": project,
                    "before": before,
                    "after": required,
                }),
            )
            .await?;
        self.owner_tasks()
            .set_project_requires_merge(project, required)
            .await?;
        self.project_merge_rule(project).await
    }

    // ---- keeping the facts fresh ----------------------------------------------

    /// Ask about one pull request and record the answer. `Err` only when the
    /// answer could not be stored; a hosting error is returned as `Ok(Some)`.
    async fn check_pull_request(
        &self,
        trace: TraceId,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<GitError>> {
        match self.git.refresh_pull_request_state(trace).await {
            Ok(r) => {
                self.pr_checks()
                    .succeeded(trace, now, now + next_check(r.pr_state))
                    .await?;
                Ok(None)
            }
            Err(e) => {
                let retry_at = match &e {
                    GitError::RateLimited {
                        reset_at,
                        retry_after,
                    } => reset_at.or_else(|| {
                        retry_after
                            .and_then(|d| Duration::from_std(d).ok())
                            .map(|d| now + d)
                    }),
                    _ => None,
                };
                self.pr_checks()
                    .failed(trace, now, &e.to_string(), retry_at)
                    .await?;
                Ok(Some(e))
            }
        }
    }

    /// Look at the task's pull requests now, before deciding whether it is
    /// done. Best effort: what is on record stays when the hosting service
    /// cannot be reached, and an unmerged record never lets a task complete.
    pub(crate) async fn refresh_task_pull_requests(&self, task: TaskId) -> CoreResult<()> {
        for trace in self.pr_checks().of_task(task).await? {
            if self.is_stopped() {
                break;
            }
            if let Some(e) = self.check_pull_request(trace, aai_core::now()).await? {
                tracing::warn!(%task, error = %e, "could not read a pull request's state");
            }
        }
        Ok(())
    }

    /// The owner asked to look now. Completes the task if it was accepted
    /// and the merge is there.
    pub async fn task_merge_check(&self, actor: &Actor, id: TaskId) -> CoreResult<TaskMergeStatus> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can ask for this check".into(),
            ));
        }
        self.reading(actor, Readable::Task(id)).await?;
        if self.is_stopped() {
            return Err(CoreError::PermissionDenied(
                "emergency stop is engaged".into(),
            ));
        }
        self.refresh_task_pull_requests(id).await?;
        self.follow_up_merged_task(id, &mut MergeTick::default())
            .await?;
        self.task_merge_status(id).await
    }

    /// One background pass: look at what is due, then finish what was merged.
    pub async fn merge_tick(&self, now: DateTime<Utc>) -> CoreResult<MergeTick> {
        let mut tick = MergeTick::default();
        let mut limited: HashSet<String> = HashSet::new();
        for due in self.pr_checks().due(now, MAX_CHECKS_PER_TICK).await? {
            if self.is_stopped() {
                return Ok(tick);
            }
            if limited.contains(&due.repository) {
                continue;
            }
            match self.check_pull_request(due.trace, now).await? {
                None => tick.checked += 1,
                Some(e) => {
                    tick.failed += 1;
                    tracing::warn!(trace = %due.trace, error = %e, "could not read a pull request's state");
                    if matches!(e, GitError::RateLimited { .. }) {
                        limited.insert(due.repository);
                    }
                }
            }
        }
        for task in self.tasks.merge_follow_ups().await? {
            if self.is_stopped() {
                return Ok(tick);
            }
            if let Err(e) = self.follow_up_merged_task(task, &mut tick).await {
                tracing::warn!(%task, error = %e, "could not finish a task after its merge");
            }
        }
        Ok(tick)
    }

    async fn follow_up_merged_task(&self, id: TaskId, tick: &mut MergeTick) -> CoreResult<()> {
        match self.tasks.follow_up_merge(id).await? {
            MergeFollowUp::NotWaiting | MergeFollowUp::StillWaiting => {}
            MergeFollowUp::Completed {
                outcome,
                accepted_by,
            } => {
                // The owner's verdict was recorded when they gave it.
                if accepted_by != aai_tasks::Actor::Owner
                    && let Some(run) = self.engine.store().list_for_task(id).await?.pop()
                {
                    self.record_task_outcome(&outcome.task, &run, true).await;
                }
                tick.completed.push(id);
            }
            MergeFollowUp::BackToReview { task, reason } => {
                tick.back_to_review.push(id);
                let n = NewNotification::new(
                    NotificationKind::SystemNotice,
                    Severity::Warning,
                    format!("\"{}\" needs your review again", task.title),
                )
                .body(reason)
                .entities(EntityRefs {
                    task: Some(id),
                    company: Some(task.company),
                    ..EntityRefs::default()
                })
                .dedupe_key(format!("merge-wait-ended:{id}"));
                self.notifications.notify(n).await?;
            }
        }
        Ok(())
    }
}
