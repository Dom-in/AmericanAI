use serde::{Deserialize, Serialize};

/// What an agent is doing right now. This is activity, distinct from the
/// employment status held by the organisation (hired, suspended, retired).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Idle,
    Available,
    Planning,
    Researching,
    Working,
    Coding,
    Testing,
    Reviewing,
    WaitingForAgent,
    /// No usable model or resource right now; resumes when one returns.
    WaitingForResources,
    /// A tool call is held for a person's decision. The run resumes from that
    /// exact call once it is decided (see `Engine::resolve_approval`).
    WaitingForApproval,
    Paused,
    SwitchingModel,
    /// Found interrupted at startup; being reconciled before it continues.
    Recovering,
    Blocked,
    Completed,
    Failed,
}

impl AgentStatus {
    /// The run has ended and will not continue.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }

    /// The run was mid-execution. Finding this status at startup means the
    /// process stopped unexpectedly.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Planning
                | Self::Researching
                | Self::Working
                | Self::Coding
                | Self::Testing
                | Self::Reviewing
                | Self::SwitchingModel
                | Self::Recovering
        )
    }

    /// Can be continued by calling `Engine::run`.
    pub fn is_resumable(self) -> bool {
        !self.is_terminal()
    }

    /// Needs a human or manager to look at it.
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::Blocked | Self::Failed | Self::WaitingForResources | Self::WaitingForApproval
        )
    }

    /// Working sub-status a model may declare for itself through `record_progress`.
    pub fn from_activity(s: &str) -> Option<Self> {
        Some(match s {
            "planning" => Self::Planning,
            "researching" => Self::Researching,
            "working" => Self::Working,
            "coding" => Self::Coding,
            "testing" => Self::Testing,
            "reviewing" => Self::Reviewing,
            _ => return None,
        })
    }
}
