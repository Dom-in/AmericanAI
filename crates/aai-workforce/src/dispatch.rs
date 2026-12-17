//! Connects tasks to agent runs.
//!
//! A task is the unit of work; a run is one employee's attempt at it. The
//! dispatcher starts a run for an assigned task, and keeps the task's status
//! true to what the agent is actually doing. An agent saying "done" is not
//! evidence: a task with acceptance criteria goes to review, and only
//! verification completes it.

use aai_core::id::{EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{AgentIdentity, AgentStatus, Engine, ModelNeeds, Run, StartRun};
use aai_tasks::{FailureCategory, FailureInfo, Task, TaskResult, TaskService, TaskStatus, Transition};
use async_trait::async_trait;
use std::sync::Arc;

/// What the dispatcher needs to know about an employee. Supplied by the
/// organisation subsystem.
#[derive(Debug, Clone)]
pub struct WorkerProfile {
    pub employee_id: EmployeeId,
    pub name: String,
    pub title: String,
    /// Role instructions: responsibilities, style, conventions.
    pub instructions: String,
    /// `AgentModelPolicy` as JSON (fallback order, permitted models...), or null.
    pub model_policy: serde_json::Value,
    /// Whether this employee works with tools.
    pub uses_tools: bool,
    /// Whether this employee's work needs a model that can see images.
    pub needs_vision: bool,
}

#[async_trait]
pub trait EmployeeDirectory: Send + Sync {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>>;
}

/// Sets up what a run needs before it is activated (for example its tool grant).
#[async_trait]
pub trait RunPreparer: Send + Sync {
    async fn prepare(&self, run: &Run) -> CoreResult<()>;
    /// The activation has ended, in whatever state.
    async fn finished(&self, _run: &Run) {}
}

#[derive(Debug, Clone)]
pub struct WorkOutcome {
    pub task: Task,
    pub run: Run,
    /// Model changes during this activation.
    pub model_switches: usize,
    /// True if an existing unfinished run was continued instead of starting a new one.
    pub resumed: bool,
}

#[derive(Clone)]
pub struct Dispatcher {
    tasks: TaskService,
    engine: Engine,
    directory: Arc<dyn EmployeeDirectory>,
    preparer: Option<Arc<dyn RunPreparer>>,
}

impl Dispatcher {
    pub fn new(tasks: TaskService, engine: Engine, directory: Arc<dyn EmployeeDirectory>) -> Self {
        Self { tasks, engine, directory, preparer: None }
    }

    pub fn with_preparer(mut self, preparer: Arc<dyn RunPreparer>) -> Self {
        self.preparer = Some(preparer);
        self
    }

    /// The unfinished run for a task, if there is one. At most one exists:
    /// this is what stops two agents working the same task unknowingly.
    pub async fn open_run(&self, task: TaskId) -> CoreResult<Option<Run>> {
        Ok(self.engine.store().list_for_task(task).await?.into_iter().rev().find(|r| !r.status.is_terminal()))
    }

    /// Start work on an assigned task, or continue its unfinished run.
    /// Drives the agent until it completes, fails, blocks, pauses or has to
    /// wait, then brings the task's status in line.
    pub async fn work_on(&self, task_id: TaskId) -> CoreResult<WorkOutcome> {
        let task = self.tasks.get_task(task_id).await?;
        if task.status.is_terminal() {
            return Err(CoreError::Conflict(format!("task \"{}\" is already {}", task.title, task.status)));
        }
        let assignee = task.assignee.ok_or_else(|| CoreError::Invalid(format!("task \"{}\" has no assignee", task.title)))?;

        let (run_id, resumed) = match self.open_run(task_id).await? {
            Some(run) if run.employee_id == assignee => (run.id, true),
            Some(run) => {
                return Err(CoreError::Conflict(format!(
                    "task \"{}\" already has an unfinished run by another employee ({}); hand it over before reassigning",
                    task.title, run.state.identity.name
                )));
            }
            None => (self.start_run(&task, assignee).await?, false),
        };

        // Reflect that work is under way. Dependency rules are enforced here by the task engine.
        if task.status != TaskStatus::InProgress {
            self.tasks.transition(task_id, Transition::to(TaskStatus::InProgress)).await?;
        }

        if let Some(p) = &self.preparer {
            p.prepare(&self.engine.store().get(run_id).await?).await?;
        }
        let ran = self.engine.run(run_id).await;
        if let Some(p) = &self.preparer {
            if let Ok(r) = &ran {
                p.finished(&r.run).await;
            }
        }
        let report = ran?;
        let task = self.settle(task_id, &report.run).await?;
        Ok(WorkOutcome { task, run: report.run, model_switches: report.switches.len(), resumed })
    }

    async fn start_run(&self, task: &Task, assignee: EmployeeId) -> CoreResult<RunId> {
        let profile = self
            .directory
            .profile(assignee)
            .await?
            .ok_or_else(|| CoreError::not_found("employee", assignee))?;
        let run = self
            .engine
            .start(StartRun {
                employee_id: assignee,
                company_id: Some(task.company),
                task_id: Some(task.id),
                objective: objective(task),
                identity: AgentIdentity { name: profile.name, title: profile.title, instructions: profile.instructions },
                needs: ModelNeeds { tools: profile.uses_tools, vision: profile.needs_vision, task_kind: task.spec.kind.clone(), policy: profile.model_policy },
            })
            .await?;
        Ok(run.id)
    }

    /// Bring the task's status in line with how the run ended.
    async fn settle(&self, task_id: TaskId, run: &Run) -> CoreResult<Task> {
        let reason = run.state.status_reason.clone();
        match run.status {
            AgentStatus::Completed => {
                let task = self.tasks.get_task(task_id).await?;
                let result = TaskResult { summary: run.state.result.clone().unwrap_or_default(), ..task.result.clone().unwrap_or_default() };
                if task.spec.acceptance_criteria.is_empty() {
                    Ok(self.tasks.complete(task_id, result).await?.task)
                } else {
                    // The agent's own report is not verification.
                    self.tasks.record_result(task_id, result).await?;
                    let t = Transition::to(TaskStatus::Reviewing).with_reason("Work finished; awaiting verification of acceptance criteria");
                    Ok(self.tasks.transition(task_id, t).await?.task)
                }
            }
            AgentStatus::Failed => {
                let info = FailureInfo { category: FailureCategory::Unknown, message: reason.unwrap_or_else(|| "the agent run failed".into()) };
                Ok(self.tasks.fail(task_id, info).await?.task)
            }
            AgentStatus::Blocked => self.hold(task_id, TaskStatus::Blocked, reason.unwrap_or_else(|| "the agent reported a blocker".into())).await,
            AgentStatus::WaitingForResources => {
                self.hold(task_id, TaskStatus::Waiting, format!("Waiting for an available model: {}", reason.unwrap_or_default())).await
            }
            AgentStatus::Paused => self.hold(task_id, TaskStatus::Waiting, format!("Paused: {}", reason.unwrap_or_default())).await,
            // Any other status means the engine returned mid-flight, which it does not do.
            other => Err(CoreError::Internal(format!("run ended in unexpected status {other:?}"))),
        }
    }

    async fn hold(&self, task_id: TaskId, status: TaskStatus, reason: String) -> CoreResult<Task> {
        Ok(self.tasks.transition(task_id, Transition::to(status).with_reason(reason)).await?.task)
    }
}

/// The objective given to the agent: the task as written, with its acceptance criteria.
fn objective(task: &Task) -> String {
    let mut s = task.title.clone();
    if !task.description.trim().is_empty() {
        s.push_str("\n\n");
        s.push_str(task.description.trim());
    }
    if !task.spec.acceptance_criteria.is_empty() {
        s.push_str("\n\nAcceptance criteria:\n");
        for (i, c) in task.spec.acceptance_criteria.iter().enumerate() {
            s.push_str(&format!("{}. {c}\n", i + 1));
        }
    }
    s
}
