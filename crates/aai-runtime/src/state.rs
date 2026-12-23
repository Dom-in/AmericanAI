use crate::engine::LoopGuardState;
use crate::model::{ModelNeeds, ModelRef};
use crate::status::AgentStatus;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Who the agent is. Copied into the run so the run is self-contained.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentIdentity {
    pub name: String,
    pub title: String,
    /// Role instructions: responsibilities, communication style, conventions.
    pub instructions: String,
}

/// Structured working memory of the run. Agents update it through the
/// `record_progress` tool; the runtime also updates it from tool results.
/// It always travels with the run, so it survives transcript trimming and
/// model switches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProgressNotes {
    pub completed: Vec<String>,
    pub decisions: Vec<String>,
    pub findings: Vec<String>,
    pub files_modified: Vec<String>,
    pub blockers: Vec<String>,
    pub pending: Vec<String>,
    pub next_action: Option<String>,
}

impl ProgressNotes {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn add_files(&mut self, files: &[String]) {
        for f in files {
            if !self.files_modified.contains(f) {
                self.files_modified.push(f.clone());
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub identity: AgentIdentity,
    pub needs: ModelNeeds,
    pub notes: ProgressNotes,
    /// The model currently serving the run. Kept across steps so work stays on
    /// one model until there is a reason to move.
    pub current_model: Option<ModelRef>,
    /// Description of the last action that definitely finished.
    pub last_completed_action: Option<String>,
    pub steps: u32,
    pub model_switches: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Why the run is waiting, paused, blocked or failed.
    pub status_reason: Option<String>,
    /// What stopped the run, as the runtime saw it. Unlike `status_reason`,
    /// which can hold an agent's own words, this is never the model's say.
    /// `None` while the run works, and where the status alone tells it all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_cause: Option<StopCause>,
    /// Final answer when completed.
    pub result: Option<String>,
    /// A handover report was written and the next model has not yet responded.
    /// While set, the latest report is included in the model's context.
    #[serde(default)]
    pub pending_handover: bool,
    /// While `WaitingForApproval`: the held call and the approval it waits for.
    #[serde(default)]
    pub awaiting_approval: Option<AwaitedApproval>,
    /// While `WaitingForResources`: the earliest time a provider said a retry
    /// could succeed, when one said so. `None` means unknown.
    #[serde(default)]
    pub retry_at: Option<DateTime<Utc>>,
    /// The loop breaker's memory of recent calls (see `LoopGuardConfig`).
    #[serde(default)]
    pub loop_guard: LoopGuardState,
    /// The owner asked for the older messages to be condensed ("Compact
    /// now"): how far. The stored transcript keeps them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<CompactionMark>,
    /// Steps whose answer stopped at its output limit, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cut_offs: Vec<CutOff>,
    /// Answers in a row with neither text nor a tool call.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub empty_answers: u32,
    /// While a model stands in for other work (an agent app at its usage
    /// limit): where its tools are confined and what to go back to. Set by
    /// the application only, never by a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<StandIn>,
}

/// A model carrying on work that is not its run's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StandIn {
    /// The only folder its tools work in, instead of the company's whole
    /// folder: the task's own.
    pub workspace: std::path::PathBuf,
    /// The run's own model needs, back once the stand-in's turn is over.
    pub own_needs: ModelNeeds,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A step whose answer was cut off because it reached the most output the
/// request allowed (the provider said so with its stop reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutOff {
    pub step: u32,
    /// The output tokens the provider reported for that answer, if it did.
    pub output_tokens: Option<u32>,
}

/// Transcript messages before `messages` are sent to the model as a summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionMark {
    pub messages: u32,
    pub at: DateTime<Utc>,
}

/// What the runtime recorded when it stopped a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StopCause {
    /// The run took the most steps a run may take.
    StepLimit,
    /// The loop breaker parked it for repeating the same call.
    LoopBreaker,
    /// The agent reported a blocker.
    Blocker,
    /// No model can serve it now. `code` is the failure's stable identifier
    /// (`ModelFailure::code`): the last model's own failure when there was
    /// one, otherwise why none was chosen.
    Model { code: String },
    /// The provider refused the request itself; another model would not help.
    RequestRejected { code: String },
    /// An external agent's launch was refused.
    LaunchRefused,
    /// An external agent was not started: a token limit applies and it has
    /// no documented way to hold a whole run to a number of tokens.
    NoRunLimit,
    /// An external agent was not started: a repository is connected, but
    /// the owner has not chosen which company works in it.
    RepositoryCompany,
    /// Not started: several repositories could hold the work.
    ChooseRepository,
    /// Not started: the repository was not downloaded to this computer.
    DownloadRepository,
    /// Not started: the owner has not let employees work in the repository.
    RepositoryClosed,
    /// Not started: the agent loads settings from the repository, and the
    /// owner has not said they trust it.
    RepositoryNotTrusted,
    /// Not started: the app's own folder holds settings or instructions the
    /// agent would load, and nobody checked them.
    AgentFiles,
    /// An external agent was not started: the owner has not allowed the
    /// employee to change files.
    FilesNotAllowed,
    /// An external agent was not started: the installed version cannot be
    /// held to the work folder.
    AgentTooOld,
    /// An external agent wanted to change files and was not allowed to. On a
    /// finished run: only some of them.
    ChangesDenied,
    /// An external agent finished without changing any file.
    NothingChanged,
    /// Not started: work folders need git, and it is not installed.
    GitMissing,
    /// A person rewound it.
    Rewound,
    /// Written by a newer version of the application.
    #[serde(other)]
    Unknown,
}

/// A tool call held for a person's decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AwaitedApproval {
    /// The approval request's id, as the tool layer issued it.
    pub approval_id: String,
    pub call_id: String,
    pub tool: String,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: RunId,
    pub employee_id: EmployeeId,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub status: AgentStatus,
    pub objective: String,
    pub state: RunState,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}
