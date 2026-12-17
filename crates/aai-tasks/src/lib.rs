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
//!
//! The crate knows employees, departments and companies only by their ids;
//! anything else it needs about people comes through [`WorkforceView`].

pub mod error;
pub mod graph;
pub mod model;
pub mod progress;
pub mod readiness;
pub mod repo;
pub mod scheduler;
pub mod service;
pub mod status;
pub mod verification;

pub use error::TaskError;
pub use graph::{BrokenChain, CriticalPath, DependencyGraph, GraphError, GraphNode};
pub use model::{
    Attachment, Deliverable, Evidence, EvidenceKind, FailureCategory, FailureInfo, Project,
    ReasonSource, StatusReason, Task, TaskResult, TaskSpec, TaskSummary, TestResults,
};
pub use progress::{
    CompanyTaskStats, Completion, EmployeeWorkload, ProgressBasis, ProjectProgress, Risk, RiskKind,
    RiskSeverity, TaskCounts,
};
pub use repo::TaskFilter;
pub use scheduler::{Candidate, ProposedAssignment, WorkforceView};
pub use service::{
    NewProject, NewTask, ProjectPatch, StatusChange, TaskDetail, TaskNode, TaskPatch, TaskService,
    Transition, TransitionOutcome,
};
pub use status::{Priority, ProjectStatus, TaskStatus};
pub use verification::{CriterionProblem, UnverifiedCriterion};
