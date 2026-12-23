//! The run loop.
//!
//! Invariants this module upholds:
//! 1. State is persisted after every step. Stopping the process at any point
//!    loses at most the step in flight.
//! 2. A handover report is persisted BEFORE a replacement model is chosen.
//! 3. A tool call is recorded before it runs. A call that already finished is
//!    never run again; a call with an unknown outcome is never re-run blindly
//!    unless it is read-only.
//! 4. A run stays on its current model until that model fails in a way that
//!    retrying will not fix.
//! 5. Every loop is bounded (steps, switches).
//! 6. A call held for a person's approval stops the run in
//!    `WaitingForApproval` before the model sees anything. The run resumes at
//!    that exact call once the decision is known ([`Engine::resolve_approval`],
//!    or [`ToolExecutor::approval_resolution`] as a fallback); the held call
//!    itself is never executed by the engine again.

use crate::RuntimeError;
use crate::context::{self, BLOCKER_TOOL, ContextBudget, PROGRESS_TOOL, build_request};
use crate::handover::{HandoverReason, HandoverReport};
use crate::model::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use crate::shaper::{NoShaping, RequestShaper};
use crate::state::{AgentIdentity, AwaitedApproval, Run, RunState, StopCause};
use crate::status::AgentStatus;
use crate::store::{ExecutionStatus, RunStore, ToolExecution};
use crate::tools::{ApprovalResolution, ToolEffect, ToolExecutor, ToolOutput};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::{CallContext, ContentPart, Message, Role};
use serde_json::json;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod approval;
mod calls;
mod compaction;
mod loops;
mod lost;
mod notes;
mod recovery;
mod rewind;
mod run_loop;
mod transitions;

pub use compaction::{CompactionReach, RunContext};
pub use loops::{LoopGuardConfig, LoopGuardState};
pub use lost::{LOST_BAD_TOOL_CALLS, LOST_FAILED, LOST_NO_ANSWER, LOST_NO_TOOLS};
pub use notes::{DeliveredNote, note_message_text, owner_note_text};
pub use rewind::{REWOUND_STATUS, RewindTo, rewind_notice};
pub use run_loop::{CALL_CANCELLED, EMPTY_ANSWER, REQUEST_CUT_OFF};

#[derive(Debug, Clone, Copy)]
pub struct EngineConfig {
    /// Total model turns a run may take before it is failed as a runaway.
    pub max_steps: u32,
    /// Model switches allowed within one call to `run` before giving up and waiting.
    pub max_switches_per_activation: u32,
    pub budget: ContextBudget,
    /// Runaway protection: when repeated identical tool calls earn a note,
    /// and when they park the run.
    pub loop_guard: LoopGuardConfig,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_steps: 60,
            max_switches_per_activation: 8,
            budget: ContextBudget::default(),
            loop_guard: LoopGuardConfig::default(),
        }
    }
}

/// Lets the application pause work: emergency stop, paused company,
/// department, project or individual agent. Checked between steps. A tool
/// call in flight is cut off only by the tool layer cancelling it (emergency
/// stop, or Stop on the run): it returns [`ToolOutput::cancelled`], is
/// recorded as [`ExecutionStatus::Cancelled`], and the run pauses. A model
/// request in flight is dropped when [`Self::cut_off`] says so.
pub trait RunControl: Send + Sync {
    /// `Some(reason)` if this run must pause now.
    fn should_pause(&self, run: &Run) -> Option<String>;

    /// A token cancelled when the run's model request in flight must end at
    /// once (emergency stop, or Stop on the run). `None`: requests are
    /// always waited for.
    fn cut_off(&self, _run: &Run) -> Option<aai_tools::CancellationToken> {
        None
    }
}

impl<F: Fn(&Run) -> Option<String> + Send + Sync> RunControl for F {
    fn should_pause(&self, run: &Run) -> Option<String> {
        self(run)
    }
}

#[derive(Debug, Clone)]
pub struct StartRun {
    pub employee_id: EmployeeId,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub objective: String,
    pub identity: AgentIdentity,
    pub needs: ModelNeeds,
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub run: Run,
    /// Model changes made during this activation: (from, to).
    pub switches: Vec<(Option<ModelRef>, ModelRef)>,
    pub handovers: usize,
}

#[derive(Clone)]
pub struct Engine {
    store: RunStore,
    bus: EventBus,
    models: Arc<dyn ModelClient>,
    tools: Arc<dyn ToolExecutor>,
    control: Arc<dyn RunControl>,
    cfg: EngineConfig,
    executing: Arc<Mutex<HashSet<RunId>>>,
    /// Working runs the owner asked to compact (see `engine/compaction.rs`).
    compacting: Arc<Mutex<HashSet<RunId>>>,
    shaper: Arc<dyn RequestShaper>,
}

/// Releases the per-run execution guard when the activation ends, however it ends.
struct Guard {
    set: Arc<Mutex<HashSet<RunId>>>,
    id: RunId,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.id);
        }
    }
}

#[derive(Default)]
struct Activation {
    exclude: Vec<ModelRef>,
    switches: Vec<(Option<ModelRef>, ModelRef)>,
    handovers: usize,
    /// Code of the last failure that took a model out of this activation.
    last_failure: Option<String>,
    /// The last model taken out of this activation, and why: what the owner
    /// reads when nothing else can take over.
    lost: Option<(ModelRef, ModelFailure)>,
    /// Shortest provider-requested wait among the failures of this activation.
    retry_after: Option<Duration>,
}

fn shortest(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// How settling one tool call left the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// Carry on with the next call or step.
    Continue,
    /// The run has stopped (blocker reported, or held for approval).
    Stop,
    /// The call was cancelled while it ran (emergency stop or Stop). The run
    /// must not carry on with the model's plan: it pauses.
    Cancelled,
}

fn exec_status(out: &ToolOutput) -> ExecutionStatus {
    if out.cancelled {
        ExecutionStatus::Cancelled
    } else if out.is_error {
        ExecutionStatus::Failed
    } else {
        ExecutionStatus::Succeeded
    }
}

impl Engine {
    pub fn new(
        db: &aai_storage::Db,
        bus: EventBus,
        models: Arc<dyn ModelClient>,
        tools: Arc<dyn ToolExecutor>,
        control: Arc<dyn RunControl>,
        cfg: EngineConfig,
    ) -> Self {
        Self {
            store: RunStore::new(db),
            bus,
            models,
            tools,
            control,
            cfg,
            executing: Arc::default(),
            compacting: Arc::default(),
            shaper: Arc::new(NoShaping),
        }
    }

    /// Shape every request of this engine's runs (see [`RequestShaper`]).
    pub fn with_shaper(mut self, shaper: Arc<dyn RequestShaper>) -> Self {
        self.shaper = shaper;
        self
    }

    pub fn store(&self) -> &RunStore {
        &self.store
    }

    /// Create a run. Nothing executes until `run` is called.
    pub async fn start(&self, s: StartRun) -> Result<Run, RuntimeError> {
        let now = aai_core::now();
        let run = Run {
            id: RunId::new(),
            employee_id: s.employee_id,
            company_id: s.company_id,
            task_id: s.task_id,
            status: AgentStatus::Available,
            objective: s.objective,
            state: RunState {
                identity: s.identity,
                needs: s.needs,
                ..Default::default()
            },
            created_at: now,
            updated_at: now,
            finished_at: None,
        };
        self.store.insert(&run).await?;
        self.store
            .append_message(
                run.id,
                &Message::user("Begin working on the objective. Record your progress as you go."),
            )
            .await?;
        Ok(run)
    }

    fn tool_specs(&self, run: &Run) -> Vec<aai_gateway::ToolSpec> {
        if !run.state.needs.tools {
            return vec![];
        }
        let mut specs = context::builtin_tools();
        specs.extend(self.shaper.runtime_tools(run));
        specs.extend(self.tools.specs(run));
        specs
    }
}

fn short(s: &str) -> String {
    if s.chars().count() > 100 {
        format!("{}…", s.chars().take(100).collect::<String>())
    } else {
        s.to_string()
    }
}
