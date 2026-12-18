//! Code enforcement of the analysis authorisation (table
//! `analysis_authorisations`, migration 0043).
//!
//! The Reverse Engineer's instructions say "do not start without the owner's
//! authorisation", but a prompt is not a control. [`AuthorisationGate::check_target`]
//! is: every `re.*` tool call (the `re.analyze` grant) must pass it before a
//! file is read, and it refuses unless the task carries an authorisation that
//! a signed-in person recorded and that lists the target file. Only
//! [`AuthorisationGate::record`] writes records, and it needs a human actor,
//! so an employee cannot authorise its own work.

use crate::authorisation::{AnalysisAuthorisation, AnalysisPurpose, check_path};
use crate::error::{JobsError, JobsResult};
use aai_core::id::{CompanyId, TaskId};
use aai_security::{Actor, Role};
use aai_storage::{Db, parse_ts, ts};
use sqlx::SqlitePool;

const UPSERT: &str = "INSERT INTO analysis_authorisations \
    (task_id, company_id, purpose, statement, files, recorded_by, session_id, recorded_at, revoked_at) \
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL) \
    ON CONFLICT(task_id) DO UPDATE SET company_id = excluded.company_id, purpose = excluded.purpose, \
    statement = excluded.statement, files = excluded.files, recorded_by = excluded.recorded_by, \
    session_id = excluded.session_id, recorded_at = excluded.recorded_at, revoked_at = NULL";
const SELECT_ACTIVE: &str = "SELECT company_id, purpose, statement, files, recorded_by, session_id, recorded_at \
    FROM analysis_authorisations WHERE task_id = ? AND revoked_at IS NULL";
const REVOKE: &str =
    "UPDATE analysis_authorisations SET revoked_at = ? WHERE task_id = ? AND revoked_at IS NULL";

type Row = (String, String, String, String, String, String, String);

fn purpose_str(p: AnalysisPurpose) -> &'static str {
    match p {
        AnalysisPurpose::Interoperability => "interoperability",
        AnalysisPurpose::SecurityResearch => "security_research",
        AnalysisPurpose::Debugging => "debugging",
        AnalysisPurpose::Compatibility => "compatibility",
    }
}

fn parse_purpose(s: &str) -> JobsResult<AnalysisPurpose> {
    AnalysisPurpose::ALL
        .into_iter()
        .find(|p| purpose_str(*p) == s)
        .ok_or_else(|| JobsError::Corrupt(format!("unknown analysis purpose \"{s}\"")))
}

/// Who may record an authorisation for `company`: a signed-in person whose
/// role runs companies and whose scope includes it.
fn recorder(actor: &Actor, company: CompanyId) -> JobsResult<&aai_security::HumanActor> {
    let Some(human) = actor.human() else {
        return Err(JobsError::PermissionDenied(
            "only a person signed in to the app can authorise analysis work".into(),
        ));
    };
    if !matches!(human.role(), Role::Owner | Role::Admin | Role::Manager) {
        return Err(JobsError::PermissionDenied(format!(
            "a {} cannot authorise analysis work",
            human.role().as_str()
        )));
    }
    if !human.scope().contains(company) {
        return Err(JobsError::PermissionDenied(
            "this company is outside your access".into(),
        ));
    }
    Ok(human)
}

#[derive(Clone)]
pub struct AuthorisationGate {
    pool: SqlitePool,
}

impl AuthorisationGate {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    /// Validate and store the authorisation for `task` (replacing an earlier
    /// one for the same task). See [`AnalysisAuthorisation::record`] for the checks.
    #[allow(clippy::too_many_arguments)]
    pub async fn record(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
        purpose: AnalysisPurpose,
        statement: &str,
        files: &[String],
        rights_confirmed: bool,
    ) -> JobsResult<AnalysisAuthorisation> {
        let human = recorder(actor, company)?;
        let auth = AnalysisAuthorisation::record(
            human,
            purpose,
            statement,
            files,
            rights_confirmed,
            aai_core::now(),
        )?;
        let files_json = serde_json::to_string(&auth.files)
            .map_err(|e| JobsError::Invalid(format!("cannot store file list: {e}")))?;
        sqlx::query(UPSERT)
            .bind(task.to_string())
            .bind(company.to_string())
            .bind(purpose_str(auth.purpose))
            .bind(&auth.statement)
            .bind(files_json)
            .bind(&auth.recorded_by)
            .bind(&auth.session_id)
            .bind(ts(auth.recorded_at))
            .execute(&self.pool)
            .await?;
        Ok(auth)
    }

    /// Withdraw the authorisation of `task`; later tool calls are refused.
    /// Returns whether there was one to withdraw.
    pub async fn revoke(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
    ) -> JobsResult<bool> {
        recorder(actor, company)?;
        let n = sqlx::query(REVOKE)
            .bind(ts(aai_core::now()))
            .bind(task.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n > 0)
    }

    /// The active authorisation of `task`, if any.
    pub async fn get(
        &self,
        task: TaskId,
    ) -> JobsResult<Option<(CompanyId, AnalysisAuthorisation)>> {
        let row: Option<Row> = sqlx::query_as(SELECT_ACTIVE)
            .bind(task.to_string())
            .fetch_optional(&self.pool)
            .await?;
        let Some((company, purpose, statement, files, recorded_by, session_id, recorded_at)) = row
        else {
            return Ok(None);
        };
        let company: CompanyId = company
            .parse()
            .map_err(|e| JobsError::Corrupt(format!("authorisation company id: {e}")))?;
        let files: Vec<String> = serde_json::from_str(&files)
            .map_err(|e| JobsError::Corrupt(format!("authorisation file list: {e}")))?;
        Ok(Some((
            company,
            AnalysisAuthorisation {
                purpose: parse_purpose(&purpose)?,
                statement,
                files,
                rights_confirmed: true,
                recorded_by,
                session_id,
                recorded_at: parse_ts(&recorded_at)?,
            },
        )))
    }

    /// May a tool call of a run in `company` on `task` read `target`
    /// (workspace-relative)? Refused when the run has no task, the task has
    /// no active authorisation, the authorisation belongs to another
    /// company, or it does not list the target.
    pub async fn check_target(
        &self,
        company: CompanyId,
        task: Option<TaskId>,
        target: &str,
    ) -> JobsResult<AnalysisAuthorisation> {
        let Some(task) = task else {
            return Err(JobsError::PermissionDenied(
                "reverse-engineering tools run only within a task that carries the owner's authorisation".into(),
            ));
        };
        let path = check_path(target).map_err(|e| JobsError::PermissionDenied(e.to_string()))?;
        let Some((owner_company, auth)) = self.get(task).await? else {
            return Err(JobsError::PermissionDenied(format!(
                "task {task} has no authorisation from the owner; ask the owner to record the purpose and confirm their right to analyse the files"
            )));
        };
        if owner_company != company {
            return Err(JobsError::PermissionDenied(
                "the authorisation on this task belongs to another company".into(),
            ));
        }
        if !auth.covers(&path) {
            return Err(JobsError::PermissionDenied(format!(
                "\"{path}\" is not among the files the owner authorised for this task ({})",
                auth.files.join(", ")
            )));
        }
        Ok(auth)
    }
}
