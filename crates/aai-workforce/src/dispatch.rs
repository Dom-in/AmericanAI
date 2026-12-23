//! Connects tasks to agent runs.
//!
//! A task is the unit of work; a run is one employee's attempt at it. The
//! dispatcher starts a run for an assigned task, and keeps the task's status
//! true to what the agent is actually doing. An agent saying "done" is not
//! evidence: a task with acceptance criteria goes to review, and only
//! verification completes it.
//!
//! A task is `InProgress` only while a run of it is actually being driven.
//! [`Dispatcher::work_on`] moves it there only after the run exists and has
//! been prepared, immediately before the engine takes over. If the engine then
//! fails without settling the run, the task goes back to the status it had
//! before (`Assigned` if it was already `InProgress`, e.g. after a restart),
//! with the error as the reason, so it never shows work that nobody is doing.
//! A failure before that point leaves the task untouched.

use aai_core::id::{EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Refusal, RefusalCode};
use aai_runtime::{AgentIdentity, AgentStatus, Engine, ModelNeeds, Run, StartRun, StopCause};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, Origin, Task, TaskError, TaskResult, TaskService,
    TaskStatus, Transition,
};
use async_trait::async_trait;
use std::sync::Arc;

mod external;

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

    /// The profile for work on `task`: the employee's own, unless what
    /// created the task says something about how it is done.
    async fn profile_for_task(
        &self,
        employee: EmployeeId,
        _task: &Task,
    ) -> CoreResult<Option<WorkerProfile>> {
        self.profile(employee).await
    }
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
    /// Work of employees staffed on an external agent CLI.
    external: Option<Arc<dyn crate::external::ExternalWork>>,
}

impl Dispatcher {
    /// `tasks` acting as [`Actor::System`] without an origin is given the
    /// origin [`Origin::worker`], so the status changes the dispatcher makes
    /// read "the system, for the work loop" in history and events. A handle
    /// acting as someone else, or with an origin, is used as given.
    pub fn new(tasks: TaskService, engine: Engine, directory: Arc<dyn EmployeeDirectory>) -> Self {
        let tasks = if tasks.actor() == Actor::System && tasks.origin().is_none() {
            tasks.acting_with_origin(Actor::System, Origin::worker())
        } else {
            tasks
        };
        Self {
            tasks,
            engine,
            directory,
            preparer: None,
            external: None,
        }
    }

    pub fn with_preparer(mut self, preparer: Arc<dyn RunPreparer>) -> Self {
        self.preparer = Some(preparer);
        self
    }

    /// Hand the tasks of employees staffed on an external agent CLI to
    /// `external` instead of the engine (see [`crate::external`]).
    pub fn with_external(mut self, external: Arc<dyn crate::external::ExternalWork>) -> Self {
        self.external = Some(external);
        self
    }

    /// The unfinished run for a task, if there is one. At most one exists:
    /// this is what stops two agents working the same task unknowingly.
    pub async fn open_run(&self, task: TaskId) -> CoreResult<Option<Run>> {
        Ok(self
            .engine
            .store()
            .list_for_task(task)
            .await?
            .into_iter()
            .rev()
            .find(|r| !r.status.is_terminal()))
    }

    /// The engine driving the runs.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Start work on an assigned task, or continue its unfinished run.
    /// Drives the agent until it completes, fails, blocks, pauses or has to
    /// wait, then brings the task's status in line.
    ///
    /// On an error the task is not left `InProgress` by this call: see the
    /// module documentation.
    pub async fn work_on(&self, task_id: TaskId) -> CoreResult<WorkOutcome> {
        let task = self.tasks.get_task(task_id).await?;
        if task.status.is_terminal() {
            return Err(Refusal::new(
                RefusalCode::TaskClosed,
                format!("task \"{}\" is already {}", task.title, task.status),
            )
            .fact("task", task.title)
            .about("task", task_id)
            .into());
        }
        let assignee = task.assignee.ok_or_else(|| {
            CoreError::Invalid(format!("task \"{}\" has no assignee", task.title))
        })?;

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
        // Someone else is driving it right now: leave the task to them.
        if self.engine.is_executing(run_id) {
            return Err(CoreError::Conflict(format!(
                "task \"{}\" is already being worked on",
                task.title
            )));
        }

        let mut run = self.engine.store().get(run_id).await?;
        if let Some(agent) = self.external_agent(assignee).await? {
            return self.work_external(task, run, &agent, resumed).await;
        }
        // A backup model carried the run on for an agent app the employee no
        // longer works through: the run is their own again, with their own
        // model needs and no longer confined to the task's folder.
        if let Some(s) = run.state.stand_in.take() {
            run.state.needs = s.own_needs;
            self.engine.store().save(&mut run).await?;
            if let Some(x) = &self.external {
                x.backup_ended(
                    &task,
                    &run,
                    "the employee no longer works through the agent app",
                )
                .await;
            }
        }
        // Still held for a person's decision: there is nothing to drive yet.
        if run.status == AgentStatus::WaitingForApproval
            && !self.engine.approval_decided(&run).await?
        {
            let task = if task.status == TaskStatus::Waiting {
                task
            } else {
                self.settle(task_id, &run).await?
            };
            return Ok(WorkOutcome {
                task,
                run,
                model_switches: 0,
                resumed: true,
            });
        }
        if let Some(p) = &self.preparer {
            p.prepare(&run).await?;
        }

        // Work is about to be under way. Dependency rules are enforced here by the task engine.
        let before = task.status;
        if before != TaskStatus::InProgress
            && let Err(e) = self
                .tasks
                .transition(task_id, Transition::to(TaskStatus::InProgress))
                .await
        {
            if let Some(p) = &self.preparer {
                p.finished(&run).await;
            }
            return Err(e.into());
        }

        let ran = self.engine.run(run_id).await;
        if let Some(p) = &self.preparer {
            match &ran {
                Ok(r) => p.finished(&r.run).await,
                Err(_) => p.finished(&run).await,
            }
        }
        let report = match ran {
            Ok(r) => r,
            Err(e) => {
                let e = CoreError::from(e);
                // Another executor got there between the check and the run: it owns the task now.
                if e.code() != "conflict" {
                    self.revert(task_id, before, &e).await;
                }
                return Err(e);
            }
        };
        let task = self.settle(task_id, &report.run).await?;
        Ok(WorkOutcome {
            task,
            run: report.run,
            model_switches: report.switches.len(),
            resumed,
        })
    }

    /// The run was not driven to a settled state: take the task out of
    /// `InProgress` again. Best effort; the original error is what is reported.
    async fn revert(&self, task_id: TaskId, before: TaskStatus, error: &CoreError) {
        let to = if before == TaskStatus::InProgress {
            TaskStatus::Assigned
        } else {
            before
        };
        let t = Transition::to(to).with_reason(format!("Work did not continue: {error}"));
        if let Err(revert) = self.tasks.transition(task_id, t).await {
            tracing::error!(task = %task_id, error = %revert, cause = %error, "could not take a task out of in-progress after its run failed");
        }
    }

    async fn start_run(&self, task: &Task, assignee: EmployeeId) -> CoreResult<RunId> {
        let profile = self
            .directory
            .profile_for_task(assignee, task)
            .await?
            .ok_or_else(|| CoreError::not_found("employee", assignee))?;
        let run = self
            .engine
            .start(StartRun {
                employee_id: assignee,
                company_id: Some(task.company),
                task_id: Some(task.id),
                objective: objective(task),
                identity: AgentIdentity {
                    name: profile.name,
                    title: profile.title,
                    instructions: profile.instructions,
                },
                needs: ModelNeeds {
                    tools: profile.uses_tools,
                    vision: profile.needs_vision,
                    task_kind: task.spec.kind.clone(),
                    policy: profile.model_policy,
                },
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
                let result = TaskResult {
                    summary: run.state.result.clone().unwrap_or_default(),
                    ..task.result.clone().unwrap_or_default()
                };
                if task.spec.acceptance_criteria.is_empty() {
                    match self
                        .tasks
                        .complete_or_await_merge(task_id, result.clone())
                        .await
                    {
                        Ok(done) => Ok(done.into_task()),
                        // Closed without merging: a person has to decide.
                        Err(e @ TaskError::PullRequestNotMerged { .. }) => {
                            self.tasks.record_result(task_id, result).await?;
                            let t = Transition::to(TaskStatus::Reviewing)
                                .with_reason(format!("Work finished, but {e}"));
                            Ok(self.tasks.transition(task_id, t).await?.task)
                        }
                        Err(e) => Err(e.into()),
                    }
                } else {
                    // The agent's own report is not verification.
                    self.tasks.record_result(task_id, result).await?;
                    let t = Transition::to(TaskStatus::Reviewing)
                        .with_reason("Work finished; awaiting verification of acceptance criteria");
                    Ok(self.tasks.transition(task_id, t).await?.task)
                }
            }
            AgentStatus::Failed => {
                let info = FailureInfo {
                    category: match run.state.stop_cause {
                        Some(StopCause::StepLimit) => FailureCategory::Planning,
                        Some(StopCause::RequestRejected { .. }) => FailureCategory::Model,
                        _ => FailureCategory::Unknown,
                    },
                    message: reason.unwrap_or_else(|| "the agent run failed".into()),
                };
                Ok(self.tasks.fail(task_id, info).await?.task)
            }
            AgentStatus::Blocked => {
                self.hold(
                    task_id,
                    TaskStatus::Blocked,
                    reason.unwrap_or_else(|| "the agent reported a blocker".into()),
                )
                .await
            }
            AgentStatus::WaitingForResources => {
                self.hold(
                    task_id,
                    TaskStatus::Waiting,
                    format!(
                        "Waiting for an available model: {}",
                        reason.unwrap_or_default()
                    ),
                )
                .await
            }
            AgentStatus::WaitingForApproval => {
                let awaited = run.state.awaiting_approval.as_ref();
                if awaited.is_some_and(|a| a.approval_id.starts_with(crate::QUESTION_PREFIX)) {
                    return self
                        .hold(
                            task_id,
                            TaskStatus::Waiting,
                            reason.unwrap_or_else(|| "waiting for your answer".into()),
                        )
                        .await;
                }
                let what = awaited
                    .map(|a| format!("`{}`", a.tool))
                    .unwrap_or_else(|| "an action".into());
                self.hold(
                    task_id,
                    TaskStatus::Waiting,
                    format!("Waiting for a person to approve {what}"),
                )
                .await
            }
            AgentStatus::Paused => {
                self.hold(
                    task_id,
                    TaskStatus::Waiting,
                    format!("Paused: {}", reason.unwrap_or_default()),
                )
                .await
            }
            // Any other status means the engine returned mid-flight, which it does not do.
            other => Err(CoreError::Internal(format!(
                "run ended in unexpected status {other:?}"
            ))),
        }
    }

    async fn hold(&self, task_id: TaskId, status: TaskStatus, reason: String) -> CoreResult<Task> {
        Ok(self
            .tasks
            .transition(task_id, Transition::to(status).with_reason(reason))
            .await?
            .task)
    }
}

/// The objective given to the agent: the task as written, with its acceptance
/// criteria. The cost preview estimates a run's prompt from it.
pub fn objective(task: &Task) -> String {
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
