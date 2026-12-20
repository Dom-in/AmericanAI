//! Readiness refresh and parent completion checks.

use super::*;

impl TaskService {
    /// Recompute Ready/Blocked across a company's whole graph from stored
    /// state. Idempotent; run it after a restart (a crash between a status
    /// change and its knock-on effects is healed here). Returns what changed.
    /// Paused tasks are never touched.
    pub async fn refresh_readiness(
        &self,
        company: CompanyId,
    ) -> Result<Vec<StatusChange>, TaskError> {
        let _guard = self.lock().await;
        let snapshot = self.snapshot(company).await?;
        let by_id = snapshot.by_id();
        let mut deps_of: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
        for (task, depends_on) in &snapshot.edges {
            deps_of.entry(*task).or_default().push(*depends_on);
        }
        let overridden: HashSet<(TaskId, TaskId)> = self
            .links()
            .overrides_for_company(company)
            .await?
            .into_iter()
            .map(|o| (o.task, o.depends_on))
            .collect();
        // Adjustments only touch tasks that have not started, and the rule only
        // looks at whether dependencies are Completed/Failed/Cancelled, so one
        // pass over the original snapshot is exact regardless of order.
        let mut changes = Vec::new();
        for task in snapshot.tasks.iter().filter(|t| t.status.is_pre_work()) {
            let views: Vec<DependencyView<'_>> = deps_of
                .get(&task.id)
                .into_iter()
                .flatten()
                .filter_map(|d| by_id.get(d))
                .map(|d| DependencyView {
                    id: d.id,
                    title: &d.title,
                    status: if overridden.contains(&(task.id, d.id)) {
                        TaskStatus::Completed
                    } else {
                        d.status
                    },
                })
                .collect();
            if let Some(adj) = readiness::evaluate(task.status, task.status_reason.as_ref(), &views)
            {
                let mut task = task.clone();
                if let Some(change) = self
                    .set_status(&mut task, adj.to, adj.reason, "readiness_refresh")
                    .await?
                {
                    changes.push(change);
                }
            }
        }
        Ok(changes)
    }

    /// The gate on `Completed`: proof, not assertion.
    pub(super) async fn check_completion(&self, task: &Task) -> Result<(), TaskError> {
        if let Some(result) = &task.result {
            if let Some(failure) = &result.failure {
                return Err(TaskError::invalid(format!(
                    "task \"{}\" cannot be completed: its result records a failure ({})",
                    task.title, failure.message
                )));
            }
            if let Some(tests) = result.test_results.as_ref().filter(|t| t.failed > 0) {
                return Err(TaskError::invalid(format!(
                    "task \"{}\" cannot be completed: its result reports {} failing test(s)",
                    task.title, tests.failed
                )));
            }
        }
        let unverified = verification::unverified_criteria(&task.spec, task.result.as_ref());
        if !unverified.is_empty() {
            return Err(TaskError::UnverifiedCriteria {
                task: task.id,
                unverified,
            });
        }
        let open: Vec<TaskId> = self
            .tasks()
            .list(&TaskFilter::default().with_parent(task.id))
            .await?
            .iter()
            .filter(|c| !c.status.is_terminal())
            .map(|c| c.id)
            .collect();
        if !open.is_empty() {
            return Err(TaskError::OpenSubtasks {
                task: task.id,
                open,
            });
        }
        // Last, so that this refusal means everything else holds
        // (see `complete_or_await_merge`).
        let pull_requests = self.blocking_pull_requests(task).await?;
        if !pull_requests.is_empty() {
            return Err(TaskError::PullRequestNotMerged {
                task: task.id,
                pull_requests,
            });
        }
        Ok(())
    }
}
