//! AmericanAI project and task engine.
//!
//! Work is the primary unit of the product, and this crate is where its rules
//! live:
//!
//! * [`status`] – task/project lifecycles with explicit transition tables.
//! * [`model`] – projects, tasks, their specs and evidence-carrying results.
//! * [`graph`] – the dependency graph: cycle rejection, ordering, ready set,
//!   blockers, critical path. Pure.
//! * [`verification`] – the evidence rule behind "never mark complete merely
//!   because someone says so". Pure.
//! * [`readiness`] – what status a task should have given its dependencies. Pure.
//! * [`TaskService`] – the validated, event-publishing API over all of it.
//! * [`scheduler`] – assignment proposals against a [`WorkforceView`].
//! * [`progress`] – progress and risk reports computed from task state only.
//! * [`overlap`] – predicted file overlap between parallel tasks, and
//!   expiring file leases while they run.
//!
//! The crate knows employees, departments and companies only by their ids;
//! anything else it needs about people comes through [`WorkforceView`].

pub mod actor;
pub mod board;
pub mod error;
pub mod graph;
pub mod history;
pub mod ids;
mod kind_words;
pub mod links;
pub mod merge_gate;
pub mod milestone;
pub mod model;
pub mod overlap;
pub mod progress;
pub mod readiness;
pub mod repo;
pub mod scheduler;
pub mod service;
pub mod status;
pub mod verification;
pub mod view;

pub use actor::{Actor, AuthorityView, Origin};
pub use board::{BoardColumn, ColumnKey, CustomStatus};
pub use error::TaskError;
pub use graph::{BrokenChain, CriticalPath, DependencyGraph, GraphError, GraphNode};
pub use history::{ActualTime, AttributedHistoryEntry, StatusHistoryEntry, TimeInStatus};
pub use ids::{CustomStatusId, LinkId, MilestoneId, SavedViewId};
pub use kind_words::{KindFrom, KindSuggestion, suggest_kind};
pub use links::{DependencyOverride, LinkKind, NewLink, TaskLink};
pub use merge_gate::{
    MergeCompletion, MergeFollowUp, MergeWait, TaskPrState, TaskPullRequest,
    unmerged as unmerged_pull_requests,
};
pub use milestone::{
    Milestone, MilestoneProgress, MilestoneStatus, Roadmap, RoadmapMilestone, RoadmapPhase,
    RoadmapTask, RoadmapUnscheduled,
};
pub use model::{
    Attachment, CompletionReport, Deliverable, Evidence, EvidenceKind, FailureCategory,
    FailureInfo, PauseInfo, PauseScope, ProgressNote, Project, ReasonSource, StatusReason, Task,
    TaskCategory, TaskResult, TaskSpec, TaskSummary, TestResults,
};
pub use progress::{
    CompanyTaskStats, Completion, EmployeeWorkload, ProgressBasis, ProjectProgress, Risk, RiskKind,
    RiskSeverity, TaskCounts, TaskProgress, TaskProgressBasis,
};
pub use repo::{TaskCursor, TaskFilter};
pub use scheduler::{Candidate, ProposedAssignment, WorkforceView};
pub use service::{
    Board, BoardLane, Claim, Clock, CustomStatusPatch, DEFAULT_MAX_REDELEGATIONS, DayCount,
    DepartmentProgress, MilestonePatch, MoveOutcome, MoveRefusal, MoveRefusalKind, NewCustomStatus,
    NewMilestone, NewProject, NewSavedView, NewTask, PauseOutcome, PausedTask, Placement,
    ProjectDashboard, ProjectPatch, ReportRange, ResumeOutcome, ResumedTask, SavedViewPatch,
    SearchBackend, StatusChange, TaskDetail, TaskNode, TaskPatch, TaskReports, TaskService,
    TimelineEntry, TimelineSource, Transition, TransitionOutcome,
};
pub use status::{Priority, ProjectStatus, TaskStatus};
pub use verification::{CriterionProblem, UnverifiedCriterion};
pub use view::{SavedView, SortKey, TaskSort, ViewLayout};
