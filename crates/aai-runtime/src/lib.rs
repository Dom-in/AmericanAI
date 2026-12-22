//! AmericanAI agent runtime.
//!
//! The central rule: **AmericanAI owns the employee's work; a model is a
//! replaceable worker.** A [`Run`] is one employee pursuing one objective. Its
//! transcript, structured progress notes, tool execution records and handover
//! reports are persisted after every step, in a provider-neutral form. Any
//! model can therefore pick the run up: after a usage limit, a provider outage,
//! a pause, or an application restart.
//!
//! The runtime knows nothing about providers. It talks to models through
//! [`ModelClient`] and to the outside world through [`ToolExecutor`]; the
//! application layer supplies both.

mod context;
mod engine;
mod handover;
mod model;
mod shaper;
mod state;
mod status;
mod store;
mod tools;

pub use context::{ContextBudget, build_request, trailing_progress};
pub use engine::{
    CALL_CANCELLED, CompactionReach, DeliveredNote, EMPTY_ANSWER, Engine, EngineConfig,
    LOST_BAD_TOOL_CALLS, LOST_FAILED, LOST_NO_ANSWER, LOST_NO_TOOLS, LoopGuardConfig,
    LoopGuardState, REQUEST_CUT_OFF, REWOUND_STATUS, RewindTo, RunContext, RunControl, RunReport,
    StartRun, note_message_text, owner_note_text, rewind_notice,
};
pub use handover::{HandoverReason, HandoverReport};
pub use model::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
pub use shaper::{CompactionOffer, NoShaping, RequestShaper};
pub use state::{
    AgentIdentity, AwaitedApproval, CompactionMark, CutOff, ProgressNotes, Run, RunState, StandIn,
    StopCause,
};
pub use status::AgentStatus;
pub use store::{
    ArchivedMessage, ExecutionStatus, MAX_NOTE_CHARS, NewNote, NoteChannel, NoteStatus, OwnerNote,
    Rewind, RewindArchive, RewindPlan, RunStore, ToolExecution, add_note_in,
};
pub use tools::{
    ApprovalResolution, NoTools, QUESTION_HOLD_PREFIX, ToolEffect, ToolExecutor, ToolOutput,
};

use aai_core::CoreError;

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("run not found: {0}")]
    RunNotFound(aai_core::id::RunId),
    #[error(transparent)]
    Storage(#[from] aai_storage::StorageError),
    #[error("run {0} is already being executed")]
    AlreadyRunning(aai_core::id::RunId),
    #[error("corrupt run state: {0}")]
    Corrupt(String),
    /// `resolve_approval` found no call of the run held for this approval
    /// (never held, already resolved, or the run has ended).
    #[error("run {run} is not waiting for approval {approval}")]
    NotAwaitingApproval {
        run: aai_core::id::RunId,
        approval: String,
    },
    /// The run cannot be rewound as asked (it is working, holds a call for a
    /// decision, or has no step after the one named).
    #[error("cannot rewind: {0}")]
    CannotRewind(String),
    /// The run's older messages cannot be condensed (it has ended, or there
    /// is too little to gain).
    #[error("cannot compact: {0}")]
    CannotCompact(String),
    /// An owner note was refused (empty, too long, or for nothing).
    #[error("invalid note: {0}")]
    InvalidNote(String),
}

impl From<sqlx::Error> for RuntimeError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<serde_json::Error> for RuntimeError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<RuntimeError> for CoreError {
    fn from(e: RuntimeError) -> Self {
        match e {
            RuntimeError::RunNotFound(id) => CoreError::not_found("run", id),
            RuntimeError::Storage(s) => s.into(),
            RuntimeError::AlreadyRunning(id) => {
                CoreError::Conflict(format!("run {id} is already being executed"))
            }
            RuntimeError::Corrupt(m) => CoreError::Internal(m),
            e @ RuntimeError::NotAwaitingApproval { .. } => CoreError::Conflict(e.to_string()),
            RuntimeError::CannotRewind(m) => CoreError::Conflict(m),
            RuntimeError::CannotCompact(m) => CoreError::Conflict(m),
            RuntimeError::InvalidNote(m) => CoreError::Invalid(m),
        }
    }
}
