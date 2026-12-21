//! AmericanAI organisation subsystem.
//!
//! Users run companies of persistent AI employees. This crate owns that
//! structure: companies with their policy, departments, employees with their
//! profile and status, the reporting hierarchy, ready-made company templates
//! and the recruitment engine.
//!
//! Layout:
//!
//! * [`model`] - domain types (serde, snake_case enums) and the status transition table;
//! * [`repo`] - SQLite repositories (rows <-> types, no rules);
//! * [`hierarchy`] - pure reporting-tree logic: roster, org chart, cycle detection, stats;
//! * [`service`] - [`OrgService`], the validated, event-emitting API;
//! * [`templates`] - company templates as data;
//! * [`recruitment`] - the deterministic, policy-enforcing recruitment engine;
//! * [`tools`] - well-known tool ids used in permissions;
//! * [`pause`] - scoped pause of an employee, department or company (owner only);
//! * [`wake`] - strict wake rules: triggers, merging duplicate wakes, cooldown and concurrency;
//! * [`quiet`] - quiet-run thresholds and the amber/red classification (display only).
//!
//! Nothing in this crate calls a model. Models may propose changes; the code
//! here decides whether they are allowed.

pub mod error;
pub mod hierarchy;
pub mod model;
pub mod pause;
pub mod quiet;
pub mod recruitment;
pub mod repo;
mod rules;
pub mod service;
pub mod templates;
pub mod tools;
pub mod wake;

pub use error::{OrgError, OrgResult};
pub use hierarchy::{
    CompanyStats, DepartmentHeadcount, DepartmentSummary, OrgChart, OrgNode, Roster,
};
pub use model::{
    Company, CompanyPatch, CompanyPolicy, Department, Employee, EmployeePatch, EmployeeProfile,
    EmployeeSummary, EmploymentStatus, MAX_REVIEW_BACKLOG_LIMIT, ModelPolicy, NewCompany,
    NewDepartment, NewEmployee, Personality, RoleKind, Skill, TransitionDenied,
};
pub use pause::{ActingHuman, PauseReason, PauseRecord, PauseScope};
pub use quiet::{QuietLevel, QuietThresholds};
pub use recruitment::{
    ApprovalRequirement, Approver, DenialCode, Recruiter, RecruitmentDecision, RecruitmentProposal,
    RecruitmentRequest, SkillMatch,
};
pub use service::{
    Comeback, ComebackObstacle, ComebackPreview, InstantiatedCompany, OrgService, SettingsChange,
    TemplateOptions,
};
pub use templates::{CompanyTemplate, DepartmentTemplate, RoleTemplate, TemplateSummary};
pub use wake::{
    Admission, MergedWake, NotWoken, WakeBatch, WakeRequest, WakeRules, WakeTrigger, admit,
    coalesce_wakes,
};

/// Current time, truncated to the microsecond precision the database stores,
/// so a record read back from SQLite equals the one that was written.
pub(crate) fn now() -> chrono::DateTime<chrono::Utc> {
    use chrono::SubsecRound;
    aai_core::now().trunc_subsecs(6)
}
