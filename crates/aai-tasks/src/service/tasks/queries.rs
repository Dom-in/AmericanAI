//! Reading tasks, details, trees and graphs, plus shared lookups and checks.

use super::*;

impl TaskService {
    pub async fn get_task(&self, id: TaskId) -> Result<Task, TaskError> {
        self.require_task(id).await
    }

    /// Tasks matching the filter, oldest first. See `list_tasks_sorted` for
    /// other orders and `search_tasks` for ranked full-text search.
    pub async fn list_tasks(&self, filter: &TaskFilter) -> Result<Vec<Task>, TaskError> {
        Ok(self.tasks().list_at(filter, self.now()).await?)
    }

    /// One page of [`TaskService::list_tasks`]: at most `limit` tasks
    /// (clamped to 1..=1000) after `after`, oldest first. Pass
    /// [`TaskCursor::after`] of the last task returned to get the next page;
    /// a page shorter than `limit` is the last one.
    pub async fn list_tasks_page(
        &self,
        filter: &TaskFilter,
        after: Option<TaskCursor>,
        limit: u32,
    ) -> Result<Vec<Task>, TaskError> {
        Ok(self
            .tasks()
            .list_page_at(filter, self.now(), after.as_ref(), limit)
            .await?)
    }

    /// How many tasks there are per status, across companies. A status
    /// without tasks is left out.
    pub async fn status_counts(&self) -> Result<HashMap<TaskStatus, usize>, TaskError> {
        Ok(self.tasks().status_counts().await?)
    }

    /// The id and title of every task of a company, finished ones included.
    pub async fn task_titles(
        &self,
        company: CompanyId,
    ) -> Result<Vec<(TaskId, String)>, TaskError> {
        Ok(self.tasks().titles(company).await?)
    }

    /// Tasks completed at or after `since`, across companies, newest first.
    pub async fn completed_since(&self, since: DateTime<Utc>) -> Result<Vec<Task>, TaskError> {
        Ok(self.tasks().completed_since(since).await?)
    }

    /// A task with its dependencies, dependents, subtasks and verification state.
    pub async fn task_detail(&self, id: TaskId) -> Result<TaskDetail, TaskError> {
        let task = self.require_task(id).await?;
        let dependencies = self
            .load_tasks(self.deps().dependencies_of(id).await?)
            .await?;
        let dependents = self
            .load_tasks(self.deps().dependents_of(id).await?)
            .await?;
        let subtasks = self
            .tasks()
            .list(&TaskFilter::default().with_parent(id))
            .await?;
        let dependency_overrides = self.links().overrides_of(id).await?;
        let overridden: HashSet<TaskId> =
            dependency_overrides.iter().map(|o| o.depends_on).collect();
        Ok(TaskDetail {
            links: self.links().links_of(id).await?,
            progress: self.task_progress(id).await?,
            column: column_of(&task),
            actual_seconds: task.actual_seconds(self.now()),
            dependency_overrides,
            blocking: dependencies
                .iter()
                .filter(|d| d.status != TaskStatus::Completed && !overridden.contains(&d.id))
                .map(|d| d.id)
                .collect(),
            unverified_criteria: verification::unverified_criteria(
                &task.spec,
                task.result.as_ref(),
            ),
            verified: verification::is_verified(&task.spec, task.result.as_ref()),
            dependencies: dependencies.iter().map(TaskSummary::from).collect(),
            dependents: dependents.iter().map(TaskSummary::from).collect(),
            subtasks: subtasks.iter().map(TaskSummary::from).collect(),
            task,
        })
    }

    /// The task and all its descendants as a tree.
    pub async fn subtask_tree(&self, root: TaskId) -> Result<TaskNode, TaskError> {
        let root = self.require_task(root).await?;
        let all = self.tasks().descendants(root.id, root.company).await?;
        let mut children: HashMap<TaskId, Vec<Task>> = HashMap::new();
        for t in all {
            if let Some(p) = t.parent {
                children.entry(p).or_default().push(t);
            }
        }
        Ok(build_tree(root, &mut children))
    }

    /// The company's dependency graph, for analysis (critical path, blockers, ordering).
    pub async fn dependency_graph(&self, company: CompanyId) -> Result<DependencyGraph, TaskError> {
        self.snapshot(company).await?.graph()
    }

    /// Measured progress of one task: see [`compute_task_progress`] for the rule.
    pub async fn task_progress(&self, id: TaskId) -> Result<TaskProgress, TaskError> {
        let task = self.require_task(id).await?;
        // Progress only looks down the tree, so only the descendants are read.
        let all = self.tasks().descendants(task.id, task.company).await?;
        let mut children: HashMap<TaskId, Vec<&Task>> = HashMap::new();
        for t in &all {
            if let Some(p) = t.parent {
                children.entry(p).or_default().push(t);
            }
        }
        Ok(compute_task_progress(&task, &children))
    }

    /// Direct dependencies of a task that still gate it: not Completed and
    /// not covered by an authorised override.
    pub(crate) async fn incomplete_dependencies(
        &self,
        task: TaskId,
    ) -> Result<Vec<TaskId>, TaskError> {
        let deps = self
            .load_tasks(self.deps().dependencies_of(task).await?)
            .await?;
        let overridden = self.overridden_dependencies(task).await?;
        Ok(deps
            .iter()
            .filter(|d| d.status != TaskStatus::Completed && !overridden.contains(&d.id))
            .map(|d| d.id)
            .collect())
    }

    /// The dependencies of `task` whose gate has been lifted by an override.
    pub(crate) async fn overridden_dependencies(
        &self,
        task: TaskId,
    ) -> Result<HashSet<TaskId>, TaskError> {
        Ok(self
            .links()
            .overrides_of(task)
            .await?
            .into_iter()
            .map(|o| o.depends_on)
            .collect())
    }

    pub(crate) async fn load_tasks(&self, ids: Vec<TaskId>) -> Result<Vec<Task>, TaskError> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.require_task(id).await?);
        }
        Ok(out)
    }

    /// Ids of the task's ancestors (parent, grandparent, ...), nearest first.
    pub(super) async fn ancestors_of(&self, task: &Task) -> Result<Vec<TaskId>, TaskError> {
        let mut out = Vec::new();
        let mut cursor = task.parent;
        while let Some(id) = cursor {
            out.push(id);
            cursor = self.require_task(id).await?.parent;
        }
        Ok(out)
    }

    pub(crate) async fn check_employee(
        &self,
        employee: EmployeeId,
        company: CompanyId,
    ) -> Result<(), TaskError> {
        match self.refs().employee_company(employee).await? {
            None => Err(TaskError::not_found("employee", employee)),
            Some(c) if c != company => Err(TaskError::CrossCompany(format!(
                "employee {employee} belongs to another company"
            ))),
            Some(_) => Ok(()),
        }
    }

    pub(crate) async fn check_department(
        &self,
        department: DepartmentId,
        company: CompanyId,
    ) -> Result<(), TaskError> {
        match self.refs().department_company(department).await? {
            None => Err(TaskError::not_found("department", department)),
            Some(c) if c != company => Err(TaskError::CrossCompany(format!(
                "department {department} belongs to another company"
            ))),
            Some(_) => Ok(()),
        }
    }
}

pub(super) fn build_tree(task: Task, children: &mut HashMap<TaskId, Vec<Task>>) -> TaskNode {
    let kids = children.remove(&task.id).unwrap_or_default();
    TaskNode {
        task,
        children: kids.into_iter().map(|k| build_tree(k, children)).collect(),
    }
}
