//! Hiring from job profiles (aai-jobs) and the tools the jobs rely on.
//!
//! * [`OrgJobs`]: aai-jobs reads the organisation through this adapter over
//!   `OrgService` (aai-jobs does not depend on aai-org).
//! * [`register_job_tools`]: the reverse-engineering tools behind the
//!   owner's recorded authorisation ([`JobsAuthoriser`]), the research
//!   notebook and the code index, registered at start.
//! * `describe`: a job draft from the owner's description.
//! * `tool_check`: one request, on a person's click, to see if a model can
//!   use tools.
//! * `hire`: preview, eligible models and the owner's confirmed hire.
//! * the connected models a hire may be offered come from
//!   [`AppCore::connected_pool`](crate::AppCore::connected_pool) (staffing).
//! * [`market`]: the Marketplace's Agents tab and a company's hiring
//!   options (official profiles and agent packages).
//! * [`template`]: an employee's job as a shareable agent package.
//! * `proposals`: hires the assistant proposed that name a job profile.
//! * `analysis_files`: the go-ahead as the task page gives it, with the files.
//! * `authorisation`: recording and withdrawing the owner's analysis
//!   authorisation for a task.

pub(crate) mod analysis_files;
mod ask_once;
mod authorisation;
mod describe;
mod hire;
pub(crate) use hire::hiring_human;
mod kept_rules;
pub mod market;
mod proposals;
pub mod template;
mod tool_check;

pub use aai_jobs::HiringOrigin;
pub use analysis_files::AnalysisGoAhead;
pub use ask_once::AiSkip;
pub use describe::{AiPart, DraftRequest, DraftedJob};
pub use hire::{
    HireModelOption, HireModelRef, HireOutcome, HirePreview, ProfileHire, StatedPurpose,
};
pub use kept_rules::{KeptRules, UnclearRule};
pub use proposals::{HireDecision, SuggestedHire};
pub use tool_check::{CheckCost, ToolCheckRequest, ToolCheckRun, ToolsTested};

use aai_core::id::{CompanyId, DepartmentId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{AuthorisationGate, CompanyFacts, JobsError, JobsResult};
use aai_org::{OrgError, OrgService};
use aai_storage::Db;
use aai_tools::ToolRegistry;
use std::path::Path;
use std::sync::Arc;

/// aai-jobs' view of the organisation.
#[derive(Clone)]
pub struct OrgJobs(pub OrgService);

impl aai_jobs::OrgDirectory for OrgJobs {
    async fn company(&self, id: CompanyId) -> JobsResult<Option<CompanyFacts>> {
        match self.0.get_company(id).await {
            Ok(c) => Ok(Some(CompanyFacts {
                id: c.id,
                name: c.name,
                allowed_tools: c.policy.allowed_tools,
                approval_policy: c.policy.approval_policy,
            })),
            Err(OrgError::CompanyNotFound(_)) => Ok(None),
            Err(e) => Err(JobsError::Storage(e.to_string())),
        }
    }

    async fn department_company(&self, id: DepartmentId) -> JobsResult<Option<CompanyId>> {
        match self.0.get_department(id).await {
            Ok(d) => Ok(Some(d.company_id)),
            Err(OrgError::DepartmentNotFound(_)) => Ok(None),
            Err(e) => Err(JobsError::Storage(e.to_string())),
        }
    }
}

/// `AuthorisationGate::check_target` for the `re.*` tools: a call is allowed
/// only for a company's run on a task whose active authorisation lists the
/// file. Any error, storage included, refuses (fails closed).
#[derive(Clone)]
pub struct JobsAuthoriser(pub AuthorisationGate);

#[async_trait::async_trait]
impl aai_retools::TargetAuthoriser for JobsAuthoriser {
    async fn authorise(
        &self,
        company: Option<CompanyId>,
        task: Option<TaskId>,
        target: &str,
    ) -> Result<(), String> {
        let Some(company) = company else {
            return Err(
                "reverse-engineering tools run only for an employee of a company, within a task"
                    .into(),
            );
        };
        self.0
            .check_target(company, task, target)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Register the job tool families, before the registry is shared:
///
/// * `re.*` (permission `re.analyze`), confined to the company workspaces
///   and refused for any file the owner did not authorise for the run's task;
/// * the research notebook (`research.*`, permission `research.notebook`);
/// * the code index (`code.*`, permission `code.read`), its cache next to
///   the workspaces folder.
pub(crate) fn register_job_tools(
    registry: &mut ToolRegistry,
    db: &Db,
    workspaces: &Path,
) -> CoreResult<()> {
    let roots = [workspaces.to_path_buf()];
    aai_retools::register_re_tools_authorised(
        registry,
        &roots,
        aai_retools::ReLimits::default(),
        Arc::new(JobsAuthoriser(AuthorisationGate::new(db))),
    )?;
    aai_researchkit::register_research_notebook(registry, db)?;
    let cache = workspaces
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .join("cache")
        .join("codeindex");
    aai_codeindex::register_code_tools(registry, &roots, cache)?;
    Ok(())
}

/// A job error as the app reports it. Nothing is swallowed.
pub(crate) fn jobs_err(e: JobsError) -> CoreError {
    match e {
        JobsError::Invalid(m) => CoreError::Invalid(m),
        JobsError::NotFound(m) => CoreError::NotFound {
            entity: "job record",
            id: m,
        },
        JobsError::Conflict(m) | JobsError::ReadOnly(m) => CoreError::Conflict(m),
        JobsError::PermissionDenied(m) => CoreError::PermissionDenied(m),
        JobsError::Storage(m) | JobsError::Corrupt(m) => CoreError::Storage(m),
    }
}

impl crate::AppCore {
    /// aai-jobs' view of this app's organisation.
    pub fn org_jobs(&self) -> OrgJobs {
        OrgJobs(self.org.clone())
    }

    /// The owner's analysis authorisations (aai-jobs, table `analysis_authorisations`).
    pub fn analysis_authorisations(&self) -> AuthorisationGate {
        AuthorisationGate::new(&self.db)
    }
}
