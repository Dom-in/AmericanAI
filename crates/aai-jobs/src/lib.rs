//! AmericanAI job profiles.
//!
//! A job profile describes a kind of employee - Researcher, Reverse Engineer,
//! Security Auditor, ... - as data: duties, skills with levels, tool ids, a
//! default approval stance, the minimum model tier, whether vision is needed,
//! the working instructions (a system-prompt section) and the deliverable
//! format.
//!
//! * [`builtin`] - the profiles shipped with the app (read-only);
//! * [`JobLibrary`] - built-in plus owner-made profiles (create, edit, clone,
//!   delete; signed-in owner or admin only);
//! * [`validate_spec`] / [`policy_flags`] - unknown tool ids are errors,
//!   tools above a company's policy are flags;
//! * [`matching_profiles`] - deterministic ranking of profiles for a task, so
//!   the planner and the assistant can propose "hire a Reverse Engineer";
//! * [`market`] - what the Marketplace's Agents tab shows, and the agent
//!   profiles third-party packages ship (untrusted, hardened);
//! * [`describe`] - a job draft from the owner's description, with or
//!   without a model's reply; a draft is only text;
//! * [`hire_proposal`] - builds, never applies, a hire from a profile;
//! * [`AnalysisAuthorisation`] / [`AuthorisationGate`] - the owner's recorded
//!   purpose and rights for reverse-engineering and audit work, enforced in
//!   code: `re.*` tool calls must pass [`AuthorisationGate::check_target`].
//!
//! The organisation is reached through [`OrgDirectory`] (implemented by
//! aai-app); this crate does not depend on aai-org.
//!
//! Nothing here calls a model or hires anyone. See `WIRING.md` for how the
//! app, planner, assistant and aai-staffing use this crate.

mod authorisation;
pub mod builtin;
pub mod describe;
mod error;
mod gate;
mod hire;
mod hiring;
pub mod market;
pub mod matching;
mod org;
mod profile;
mod skill;
mod store;
mod template;
mod tier;
pub mod tools;

pub use authorisation::{AnalysisAuthorisation, AnalysisPurpose};
pub use builtin::{RESEARCHER, REVERSE_ENGINEER, builtin_profile, builtin_profiles};
pub use error::{JobsError, JobsResult};
pub use gate::AuthorisationGate;
pub use hire::{
    HireModelPolicy, HirePersonality, HireProposal, HireRequest, HireRole, employee_instructions,
    hire_proposal, propose_hire,
};
pub use hiring::{
    HiringOptionRow, HiringOptions, HiringOrigin, PACKAGE_SOURCE_PREFIX, PackageSource,
    UNKNOWN_PACKAGE,
};
pub use market::{
    AGENT_CATEGORIES, AgentMeta, PackageAgent, WithheldReason, WithheldTool, builtin_meta,
    parse_package_agent, withhold_for_package,
};
pub use matching::{PROPOSE_MIN_SCORE, ProfileMatch, matching_profiles, matching_profiles_in};
pub use org::{CompanyFacts, OrgDirectory};
pub use profile::{
    JobProfile, JobSpec, PolicyFlag, ProfileOrigin, policy_flags, title_key, validate_spec,
};
pub use skill::{JobSkill, normalize_name};
pub use store::{CUSTOM_PREFIX, JobLibrary};
pub use template::{AgentTemplate, EmployeeJob, agent_template};
pub use tier::MinTier;
