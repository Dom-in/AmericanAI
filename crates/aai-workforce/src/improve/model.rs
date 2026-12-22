//! What the learning loop keeps, as the screens see it.

use super::best::BestFor;
use super::cause::FailureFacts;
use super::measure::Measure;
use super::repeat::RepeatedWork;
use super::share::ShareTarget;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_memory::MemoryId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub type LearnedId = Uuid;

/// An enum stored and sent as its snake_case name.
macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vm])* $v),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }

            pub(super) fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$v),)+ _ => None }
            }
        }
    };
}

text_enum!(LearnedKind {
    /// Given to the employee's later work.
    Lesson = "lesson",
    /// Something only the owner can do.
    Advice = "advice",
});

text_enum!(LearnedState {
    /// In use; whether it helps is not known yet. For advice: not done yet.
    Trying = "trying",
    /// In use to stay. For advice: the owner did it.
    Kept = "kept",
    /// Out of use: it did not help, or it made room.
    Retired = "retired",
    /// Out of use: the owner said so.
    Forgotten = "forgotten",
});

impl LearnedState {
    pub fn in_use(self) -> bool {
        matches!(self, Self::Trying | Self::Kept)
    }
}

text_enum!(
    /// One step in the improvement history.
    LearnedAction {
        Learned = "learned",
        /// The same problem came up again.
        CameUpAgain = "came_up_again",
        /// The numbers say it helped; it stays.
        Helped = "helped",
        /// The numbers say it did not help; out of use.
        DidNotHelp = "did_not_help",
        /// The employee had too many lessons; the weakest went.
        MadeRoom = "made_room",
        Kept = "kept",
        Changed = "changed",
        Forgotten = "forgotten",
        Undone = "undone",
        /// Passed on to colleagues; on their copy, the first step.
        Shared = "shared",
    }
);

impl LearnedAction {
    /// Whether the owner can take this step back.
    pub fn can_undo(self) -> bool {
        matches!(
            self,
            Self::DidNotHelp | Self::MadeRoom | Self::Kept | Self::Changed | Self::Forgotten
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LearnedEvent {
    pub at: DateTime<Utc>,
    /// The owner, or the application by its fixed rules.
    pub by_owner: bool,
    pub action: LearnedAction,
    /// The numbers the application decided on.
    pub measure: Option<Measure>,
    /// What an undo needs. Not shown.
    #[serde(skip)]
    pub(crate) detail: Value,
}

/// Something learned, as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LearnedItem {
    pub id: LearnedId,
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub kind: LearnedKind,
    /// A [`super::FailureRule`], or `accepted`, `corrected`, `repeated_failure`.
    pub rule: String,
    pub tool: Option<String>,
    pub state: LearnedState,
    pub decided_by_owner: bool,
    /// The text given to the employee. Empty for advice.
    pub text: String,
    pub edited: bool,
    pub task_id: Option<TaskId>,
    pub task_title: Option<String>,
    pub created_at: DateTime<Utc>,
    /// How often the problem was recorded.
    pub times: u32,
    /// Later tasks that were given it.
    pub given_to: u32,
    /// `None`: there is nothing to count for this kind of lesson.
    pub measure: Option<Measure>,
    /// The colleague who learned it first, when the owner passed it on.
    pub shared_from: Option<String>,
    /// Who else could use it. Only for a lesson that is kept.
    pub share_with: Vec<ShareTarget>,
    /// The step "Undo" takes back.
    pub can_undo: Option<LearnedAction>,
    /// Oldest first.
    pub history: Vec<LearnedEvent>,
    #[serde(skip)]
    pub(crate) work_kind: String,
    #[serde(skip)]
    pub(crate) memory_id: Option<MemoryId>,
    #[serde(skip)]
    pub(crate) title: String,
    #[serde(skip)]
    pub(crate) signature: Option<String>,
    #[serde(skip)]
    pub(crate) in_use_since: DateTime<Utc>,
}

/// The latest step that can be taken back, if nothing after it stands in the way.
pub(super) fn undoable(history: &[LearnedEvent]) -> Option<&LearnedEvent> {
    history
        .iter()
        .rev()
        .find(|e| {
            !matches!(
                e.action,
                LearnedAction::CameUpAgain | LearnedAction::Helped | LearnedAction::Shared
            )
        })
        .filter(|e| e.action.can_undo())
}

/// Work that went wrong, with its likely cause.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FailureItem {
    pub id: Uuid,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub task_id: TaskId,
    pub task_title: String,
    pub at: DateTime<Utc>,
    pub rule: String,
    pub cause: String,
    pub facts: FailureFacts,
    pub learned_id: Option<LearnedId>,
}

/// Everything the page shows for one company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompanyLearning {
    pub company_id: CompanyId,
    /// Newest first.
    pub items: Vec<LearnedItem>,
    /// Newest first, the latest only.
    pub failures: Vec<FailureItem>,
    /// Repeated work with a drafted skill that waits for the owner.
    pub repeated: Vec<RepeatedWork>,
    /// Who, or which model, did each kind of work best.
    pub best: Vec<BestFor>,
    /// Names of employees whose learning is switched off.
    pub switched_off: Vec<String>,
}
