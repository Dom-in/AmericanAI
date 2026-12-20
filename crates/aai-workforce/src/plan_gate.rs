//! Plan, then approve, then execute (FG-11).
//!
//! For tasks it applies to (an option per company, per employee or per task,
//! see [`PlanFirstMode`]; the most specific one set wins), the employee may
//! only read and investigate until a person has approved its plan:
//!
//! 1. [`PlanGate`] sits in front of the run's tools. While the task has no
//!    approved plan it offers only read-only tools and `plan.submit`, and
//!    refuses every other call in code, whatever the model asks for.
//! 2. The employee calls `plan.submit` ([`PlanSubmitTool`]). The call is
//!    always held for a person in the normal approval flow
//!    (`tool_approvals`, decided only by a verified human, audited), so the
//!    run waits as for any held call.
//! 3. The person approves (optionally after editing the plan, stored with
//!    [`PlanStore::save_edit`]) or requests changes (a rejection with a note,
//!    which the employee reads as the tool's result and revises).
//! 4. The approved call runs once: it records the approved plan and opens
//!    the gate for the task. The employee is told the plan to follow.
//!
//! The gate decides from stored data only; nothing the model writes can
//! open it.

mod store;
mod tool;

pub use store::{PlanFirstMode, PlanScope, PlanStore, TaskPlanRecord};
pub use tool::{PLAN_SUBMIT, PlanSubmitTool, render_plan};

use crate::blocks;
use crate::dispatch::RunPreparer;
use aai_core::id::{RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::ToolSpec;
use aai_runtime::{ApprovalResolution, Run, RunStore, ToolEffect, ToolExecutor, ToolOutput};
use aai_tasks::{Priority, Task, TaskService};
use aai_tools::{ToolError, ToolRegistry};
use async_trait::async_trait;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// Opening line of the plan-first note in a run's instructions.
pub const PLAN_FIRST_BEGIN: &str = "<plan-first>";
/// Closing line of the plan-first note.
pub const PLAN_FIRST_END: &str = "</plan-first>";

const MODEL_NAME: &str = "plan_submit";

fn is_plan_submit(tool: &str) -> bool {
    tool == PLAN_SUBMIT || tool == MODEL_NAME
}

/// Which runs must plan first, and which tasks have an approved plan.
/// Shared by the gate and the tool; rebuilt from storage at every activation.
#[derive(Clone, Default)]
pub(crate) struct PlanState {
    runs: Arc<RwLock<HashMap<RunId, TaskId>>>,
    approved: Arc<RwLock<HashSet<TaskId>>>,
}

impl PlanState {
    fn required_task(&self, run: RunId) -> Option<TaskId> {
        self.runs.read().ok()?.get(&run).copied()
    }
    fn is_approved(&self, task: TaskId) -> bool {
        self.approved.read().is_ok_and(|a| a.contains(&task))
    }
    pub(crate) fn set_approved(&self, task: TaskId) {
        if let Ok(mut a) = self.approved.write() {
            a.insert(task);
        }
    }
}

/// Whether `mode` asks for a plan before work on `task`.
pub fn plan_required(mode: PlanFirstMode, task: &Task) -> bool {
    match mode {
        PlanFirstMode::Off => false,
        PlanFirstMode::Always => true,
        PlanFirstMode::Large { min_effort } => {
            task.priority == Priority::Critical
                || min_effort
                    .zip(task.spec.estimated_effort)
                    .is_some_and(|(min, effort)| effort >= min)
        }
    }
}

/// The plan-first feature: its store, its tool and its gate.
#[derive(Clone)]
pub struct PlanFirst {
    store: PlanStore,
    state: PlanState,
}

impl PlanFirst {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            store: PlanStore::new(pool),
            state: PlanState::default(),
        }
    }

    pub fn store(&self) -> &PlanStore {
        &self.store
    }

    /// Register `plan.submit` in the employees' registry.
    pub fn register(&self, registry: &mut ToolRegistry) -> Result<(), ToolError> {
        registry.register(PlanSubmitTool::new(self.store.clone(), self.state.clone()))
    }

    /// The option that applies to `task` (task, then employee, then company).
    pub async fn mode_for(&self, task: &Task) -> CoreResult<PlanFirstMode> {
        let mut scopes = vec![PlanScope::Task(task.id)];
        if let Some(e) = task.assignee {
            scopes.push(PlanScope::Employee(e));
        }
        scopes.push(PlanScope::Company(task.company));
        for s in scopes {
            if let Some(m) = self.store.mode_at(s).await? {
                return Ok(m);
            }
        }
        Ok(PlanFirstMode::Off)
    }

    /// A gate in front of `inner` (the run's tools and their preparer).
    pub fn gate<I>(&self, inner: Arc<I>, tasks: TaskService, runs: RunStore) -> PlanGate<I>
    where
        I: ToolExecutor + RunPreparer + 'static,
    {
        PlanGate {
            plan: self.clone(),
            inner,
            tasks,
            runs,
        }
    }
}

/// The run's tools behind the plan-first gate. Also the preparer of the
/// tools it wraps, so it can know each activation's state before the model
/// is offered anything.
pub struct PlanGate<I> {
    plan: PlanFirst,
    inner: Arc<I>,
    tasks: TaskService,
    runs: RunStore,
}

fn note_for(approved: Option<&str>) -> String {
    match approved {
        None => format!(
            "{PLAN_FIRST_BEGIN}\nThis task needs a plan approved by a person before you change anything. Investigate \
             with the read-only tools you have, then hand in your plan with plan_submit (summary, steps, the files \
             and tools you expect to use, risks). The call waits for the person's decision. If they ask for changes, \
             revise the plan and submit it again. Until a plan is approved, every other tool is refused.\n{PLAN_FIRST_END}\n"
        ),
        Some(text) => format!(
            "{PLAN_FIRST_BEGIN}\nYour plan for this task was approved. Follow it; if the work needs a different \
             approach, stop and explain why. The approved plan is data from this task's record:\n{}\n{PLAN_FIRST_END}\n",
            blocks_safe(text)
        ),
    }
}

/// The approved text may contain the employee's own words: keep it from
/// closing the note.
fn blocks_safe(text: &str) -> String {
    aai_tools::defuse_tags(text, &["plan-first", aai_tools::UNTRUSTED_TAG])
}

impl<I> PlanGate<I>
where
    I: ToolExecutor + RunPreparer + 'static,
{
    async fn approved_text(&self, task: TaskId) -> CoreResult<Option<String>> {
        Ok(self
            .plan
            .store
            .for_task(task)
            .await?
            .into_iter()
            .rev()
            .find_map(|p| p.approved_text))
    }

    async fn write_note(&self, run: &Run, note: &str) -> CoreResult<()> {
        let mut stored = self.runs.get(run.id).await?;
        let base = blocks::strip_block(
            &stored.state.identity.instructions,
            PLAN_FIRST_BEGIN,
            PLAN_FIRST_END,
        );
        let updated = blocks::join(&base, note);
        if updated != stored.state.identity.instructions {
            stored.state.identity.instructions = updated;
            self.runs.save(&mut stored).await?;
        }
        Ok(())
    }

    async fn refresh(&self, run: &Run) -> CoreResult<()> {
        if let Ok(mut r) = self.plan.state.runs.write() {
            r.remove(&run.id);
        }
        let Some(task_id) = run.task_id else {
            return self.write_note(run, "").await;
        };
        let task = self
            .tasks
            .get_task(task_id)
            .await
            .map_err(CoreError::from)?;
        if !plan_required(self.plan.mode_for(&task).await?, &task) {
            return self.write_note(run, "").await;
        }
        let approved = self.plan.store.has_approved_plan(task_id).await?;
        if approved {
            self.plan.state.set_approved(task_id);
        } else if let Ok(mut a) = self.plan.state.approved.write() {
            a.remove(&task_id);
        }
        self.plan
            .state
            .runs
            .write()
            .map_err(|_| CoreError::Internal("plan gate lock poisoned".into()))?
            .insert(run.id, task_id);
        let text = if approved {
            self.approved_text(task_id).await?
        } else {
            None
        };
        self.write_note(run, &note_for(text.as_deref())).await
    }
}

#[async_trait]
impl<I> RunPreparer for PlanGate<I>
where
    I: ToolExecutor + RunPreparer + 'static,
{
    /// Fails the activation when the plan-first state cannot be read: the
    /// gate never opens on an error.
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        self.inner.prepare(run).await?;
        self.refresh(run).await
    }

    async fn finished(&self, run: &Run) {
        self.inner.finished(run).await;
        if let Ok(mut r) = self.plan.state.runs.write() {
            r.remove(&run.id);
        }
    }
}

#[async_trait]
impl<I> ToolExecutor for PlanGate<I>
where
    I: ToolExecutor + RunPreparer + 'static,
{
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        let specs = self.inner.specs(run);
        match self.plan.state.required_task(run.id) {
            Some(task) if !self.plan.state.is_approved(task) => specs
                .into_iter()
                .filter(|s| {
                    is_plan_submit(&s.name) || self.inner.effect(&s.name) == ToolEffect::Read
                })
                .collect(),
            _ => specs
                .into_iter()
                .filter(|s| !is_plan_submit(&s.name))
                .collect(),
        }
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        self.inner.effect(tool)
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        match self.plan.state.required_task(run.id) {
            None if is_plan_submit(tool) => {
                return ToolOutput::error(
                    "ERROR [permission_denied]: no plan is needed for this task; plan_submit is not available",
                );
            }
            Some(task) if !self.plan.state.is_approved(task) => {
                let allowed = is_plan_submit(tool) || self.inner.effect(tool) == ToolEffect::Read;
                // Approved since this activation began (decided while the run waited)?
                let approved_now =
                    !allowed && matches!(self.plan.store.has_approved_plan(task).await, Ok(true));
                if approved_now {
                    self.plan.state.set_approved(task);
                } else if !allowed {
                    return ToolOutput::error(
                        "ERROR [plan_required]: this task needs a plan approved by a person first. Only read-only \
                         tools may be used until then; hand in your plan with plan_submit and wait for the decision.",
                    );
                }
            }
            Some(_) if is_plan_submit(tool) => {
                return ToolOutput::error(
                    "ERROR [permission_denied]: the plan for this task is already approved; follow it",
                );
            }
            _ => {}
        }
        self.inner.execute(run, tool, arguments).await
    }

    async fn approval_resolution(
        &self,
        run: &Run,
        approval_id: &str,
    ) -> Option<ApprovalResolution> {
        self.inner.approval_resolution(run, approval_id).await
    }
}
