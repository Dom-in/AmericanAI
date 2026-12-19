//! The owner's authorisation for reverse-engineering and audit work on a
//! task (aai-jobs `AuthorisationGate`). Recording needs a signed-in owner,
//! admin or manager with the company in scope (the gate checks); the task
//! must belong to that company. Every `re.*` tool call is then checked
//! against it in code (see `JobsAuthoriser`).

use super::jobs_err;
use crate::AppCore;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{AnalysisAuthorisation, AnalysisPurpose};
use aai_security::Actor;

impl AppCore {
    async fn task_in_company(&self, company: CompanyId, task: TaskId) -> CoreResult<()> {
        let t = self.tasks.get_task(task).await?;
        if t.company != company {
            return Err(CoreError::PermissionDenied(
                "this task belongs to another company".into(),
            ));
        }
        Ok(())
    }

    /// Record (or replace) the authorisation for `task`.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_analysis_authorisation(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
        purpose: AnalysisPurpose,
        statement: &str,
        files: &[String],
        rights_confirmed: bool,
    ) -> CoreResult<AnalysisAuthorisation> {
        self.task_in_company(company, task).await?;
        self.analysis_authorisations()
            .record(
                actor,
                company,
                task,
                purpose,
                statement,
                files,
                rights_confirmed,
            )
            .await
            .map_err(jobs_err)
    }

    /// Withdraw the authorisation of `task`; later `re.*` calls are refused.
    pub async fn revoke_analysis_authorisation(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
    ) -> CoreResult<bool> {
        self.task_in_company(company, task).await?;
        self.analysis_authorisations()
            .revoke(actor, company, task)
            .await
            .map_err(jobs_err)
    }

    /// The active authorisation of `task`, if any.
    pub async fn analysis_authorisation(
        &self,
        task: TaskId,
    ) -> CoreResult<Option<AnalysisAuthorisation>> {
        Ok(self
            .analysis_authorisations()
            .get(task)
            .await
            .map_err(jobs_err)?
            .map(|(_, a)| a))
    }
}
