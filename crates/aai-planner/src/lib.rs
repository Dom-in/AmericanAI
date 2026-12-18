//! AmericanAI planning loop.
//!
//! The owner states an objective; the company's CEO turns it into a plan the
//! owner can review - a project, ordered milestones, and tasks with acceptance
//! criteria, dependencies, required skills and proposed owners - and nothing
//! is created until the plan is approved. Later, managers re-plan tasks that
//! are blocked or have failed.
//!
//! * [`plan`] - the versioned plan document.
//! * [`validate`], [`rules`] - deterministic validation, independent of any
//!   model, and the documented rule lists behind it.
//! * [`resolve`] - deterministic completion of a parsed plan (owners,
//!   staffing gaps, answers).
//! * [`schema`], [`prompts`], [`context`] - the structured-output contract,
//!   every prompt text, and how untrusted data is delimited and budgeted.
//! * [`session`], [`critique`], [`diff`] - planning sessions, their
//!   revisions, the review findings and the difference between revisions.
//! * [`replan`] - re-planning proposals for blocked or failed tasks.
//! * [`view`] - the three traits the application implements:
//!   [`PlannerModel`], [`CompanyView`] and [`PlanSink`].
//! * [`PlannerService`] - the persisted, resumable loop over all of it.
//!
//! There is no plan generator in this crate other than the model behind
//! [`PlannerModel`]. Without one, planning operations return
//! [`PlannerError::NotConfigured`].

pub mod context;
pub mod critique;
pub mod diff;
pub mod error;
mod graph;
pub mod ids;
mod output;
pub mod plan;
pub mod prompts;
pub mod replan;
pub mod resolve;
pub mod rules;
pub mod schema;
mod service;
pub mod session;
mod store;
pub mod validate;
pub mod view;

pub use critique::{Critique, CritiqueOutcome, Finding, FindingSeverity, Verdict};
pub use diff::{PlanDiff, TaskChange, diff_plans};
pub use error::{PlannerError, PlannerResult};
pub use ids::{PlanSessionId, ReplanId};
pub use plan::{
    Estimate, EstimateUnit, Milestone, OpenQuestion, OwnerRole, OwnerSource, PLAN_VERSION, Plan,
    PlanTask, Priority, Risk, Severity, StaffingGap, SuggestedOwner, TaskKind,
};
pub use replan::{
    FailureReport, HistoryEntry, RelatedTask, Replan, ReplanApplyReport, ReplanChange,
    ReplanRecord, ReplanRequest, ReplanStatus, ReplanTrigger, TaskSnapshot, resolve_replan,
    validate_replan,
};
pub use resolve::{resolve_owner, resolve_plan};
pub use schema::{StructuredOutput, critique_schema, plan_schema, replan_schema};
pub use service::{DEFAULT_CONTEXT_BUDGET_TOKENS, OutputCaps, PlannerConfig, PlannerService};
pub use session::{
    Answer, ApplyReport, ApprovalRecord, Decision, NewSession, OwnerApproval, PlannerActor,
    PlanningSession, Producer, Revision, RevisionInput, SessionStatus, requires_owner_approval,
};
pub use validate::{IssueCode, PlanLimits, ValidationIssue, ValidationReport, validate_plan};
pub use view::{
    CompanyProfile, CompanySnapshot, CompanyView, ContextDocument, ExistingProject, ItemKind,
    MemberSkill, MilestoneDraft, Origin, OriginScope, PlanSink, PlannerModel, ProjectDraft,
    RosterMember, TaskDraft, TaskHold,
};
