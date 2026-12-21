//! Job profiles (aai-jobs). Reading is open; creating, cloning, editing and
//! deleting custom profiles is done as the signed-in session (the library
//! authorises it) and audited.
//!
//! Hiring from a profile (preview, models, confirm, suggested hires) runs in
//! aai-app (`AppCore::job_hire_*`); a hire happens only on the signed-in
//! owner's click and is audited. The owner's analysis authorisation for a
//! task is recorded and withdrawn here too.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_app::jobs::{
    DraftRequest, DraftedJob, HireDecision, HireModelOption, HireOutcome, HirePreview, ProfileHire,
    SuggestedHire, ToolCheckRequest, ToolCheckRun, UnclearRule,
};
use aai_core::id::{CompanyId, DepartmentId, TaskId};
use aai_jobs::{AnalysisAuthorisation, AnalysisPurpose, JobProfile, JobSpec, PolicyFlag};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

#[tauri::command]
pub async fn job_profiles_list(state: State<'_, AppState>) -> ApiResult<Vec<JobProfile>> {
    Ok(state.signed_in().await?.jobs.list().await?)
}

#[tauri::command]
pub async fn job_profile_get(state: State<'_, AppState>, id: String) -> ApiResult<JobProfile> {
    Ok(state.signed_in().await?.jobs.get(&id).await?)
}

/// What an editor shows while typing: validation problems and what the
/// company's policy would withhold.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileCheck {
    pub problems: Vec<String>,
    pub flags: Vec<PolicyFlag>,
}

#[tauri::command]
pub async fn job_profile_check(
    state: State<'_, AppState>,
    spec: JobSpec,
    company_id: CompanyId,
) -> ApiResult<ProfileCheck> {
    let company = state
        .reading(Readable::Company(company_id))
        .await?
        .org
        .get_company(company_id)
        .await?;
    let facts = aai_jobs::CompanyFacts {
        id: company.id,
        name: company.name,
        allowed_tools: company.policy.allowed_tools,
        approval_policy: company.policy.approval_policy,
    };
    let flags = aai_jobs::policy_flags(&spec, &facts);
    let problems = match aai_jobs::validate_spec(spec) {
        Ok(_) => Vec::new(),
        Err(e) => vec![e.to_string()],
    };
    Ok(ProfileCheck { problems, flags })
}

async fn record(
    state: &AppState,
    actor: &aai_security::Actor,
    action: &str,
    id: &str,
    details: Value,
) {
    state
        .core
        .record_change(
            actor,
            ChangeRecord::new(action, "job_profile")
                .id(id)
                .details(details),
        )
        .await;
}

#[tauri::command]
pub async fn job_profile_create(
    state: State<'_, AppState>,
    spec: JobSpec,
) -> ApiResult<JobProfile> {
    let actor = state.owner.current().await?.actor();
    let profile = state.core.jobs.create(&actor, spec).await?;
    record(
        &state,
        &actor,
        "job_profile.create",
        &profile.id,
        json!({ "title": profile.title() }),
    )
    .await;
    Ok(profile)
}

/// Copy a profile, then give the copy the edited spec (version 1 → 2).
#[tauri::command]
pub async fn job_profile_clone(
    state: State<'_, AppState>,
    source_id: String,
    spec: JobSpec,
) -> ApiResult<JobProfile> {
    let actor = state.owner.current().await?.actor();
    let copy = state
        .core
        .jobs
        .clone_profile(&actor, &source_id, Some(&spec.title))
        .await?;
    let profile = state
        .core
        .jobs
        .update(&actor, &copy.id, copy.version, spec)
        .await?;
    record(
        &state,
        &actor,
        "job_profile.clone",
        &profile.id,
        json!({ "source_id": source_id, "title": profile.title() }),
    )
    .await;
    Ok(profile)
}

#[tauri::command]
pub async fn job_profile_update(
    state: State<'_, AppState>,
    id: String,
    version: i64,
    spec: JobSpec,
) -> ApiResult<JobProfile> {
    let actor = state.owner.current().await?.actor();
    let profile = state.core.jobs.update(&actor, &id, version, spec).await?;
    record(
        &state,
        &actor,
        "job_profile.update",
        &id,
        json!({ "version": profile.version }),
    )
    .await;
    Ok(profile)
}

#[tauri::command]
pub async fn job_profile_delete(
    state: State<'_, AppState>,
    id: String,
    version: i64,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state.core.jobs.delete(&actor, &id, version).await?;
    record(
        &state,
        &actor,
        "job_profile.delete",
        &id,
        json!({ "version": version }),
    )
    .await;
    Ok(())
}

/// Tool grants a profile may list, and the `re.*` tool ids behind `re.analyze`.
#[derive(Debug, Clone, Serialize)]
pub struct KnownTools {
    pub grants: Vec<String>,
    pub re_tool_ids: Vec<String>,
}

#[tauri::command]
pub async fn job_known_tools(state: State<'_, AppState>) -> ApiResult<KnownTools> {
    state.signed_in().await?;
    Ok(KnownTools {
        grants: aai_jobs::tools::known_tools()
            .into_iter()
            .map(str::to_string)
            .collect(),
        re_tool_ids: aai_retools::TOOL_IDS
            .iter()
            .map(|s| s.to_string())
            .collect(),
    })
}

/// A job draft from the owner's description. Saves nothing and hires nobody;
/// a model is asked only when the owner picked one (aai-app jobs/describe.rs).
#[tauri::command]
pub async fn job_draft(state: State<'_, AppState>, request: DraftRequest) -> ApiResult<DraftedJob> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.job_draft(&actor, &request).await?)
}

/// "Check it now": one small real request, only on the owner's click, to see
/// whether a model can use tools (aai-app checks access and limits, and
/// audits it).
#[tauri::command]
pub async fn job_check_tools(
    state: State<'_, AppState>,
    request: ToolCheckRequest,
) -> ApiResult<ToolCheckRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.check_model_tools(&actor, &request).await?)
}

/// Every connected model, with whether a hire from the profile may run on it.
#[tauri::command]
pub async fn job_hire_models(
    state: State<'_, AppState>,
    profile_id: String,
    company_id: CompanyId,
    _department_id: Option<DepartmentId>,
) -> ApiResult<Vec<HireModelOption>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .job_hire_models(&profile_id, company_id)
        .await?)
}

/// The hire proposal and aai-org's decision, without hiring.
#[tauri::command]
pub async fn job_hire_preview(
    state: State<'_, AppState>,
    profile_id: String,
    company_id: CompanyId,
    department_id: Option<DepartmentId>,
) -> ApiResult<HirePreview> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .job_hire_preview(&profile_id, company_id, department_id)
        .await?)
}

/// The owner's click on Hire: hires as the signed-in session (owner or admin).
#[tauri::command]
pub async fn job_hire_confirm(
    state: State<'_, AppState>,
    request: ProfileHire,
) -> ApiResult<HireOutcome> {
    let actor = state.owner.current().await?.actor();
    let outcome = state.core.job_hire_confirm(&actor, &request).await?;
    record(
        &state,
        &actor,
        "job.hire",
        &request.profile_id,
        json!({ "request": request, "outcome": outcome }),
    )
    .await;
    Ok(outcome)
}

/// Employees whose job is gone, for the owner to decide when they ask.
#[tauri::command]
pub async fn job_rules_unclear(state: State<'_, AppState>) -> ApiResult<Vec<UnclearRule>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.job_rules_unclear(&actor).await?)
}

#[tauri::command]
pub async fn job_hire_proposals_list(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<SuggestedHire>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.job_hire_proposals(&actor, company_id).await?)
}

#[tauri::command]
pub async fn job_hire_proposal_decide(
    state: State<'_, AppState>,
    id: aai_assistant::StaffProposalId,
    decision: HireDecision,
) -> ApiResult<Option<HireOutcome>> {
    let actor = state.owner.current().await?.actor();
    let outcome = state
        .core
        .job_hire_proposal_decide(&actor, id, &decision)
        .await?;
    record(
        &state,
        &actor,
        "job.hire_proposal.decide",
        &id.to_string(),
        json!({ "decision": decision, "outcome": outcome }),
    )
    .await;
    Ok(outcome)
}

/// The owner's purpose and file list for analysis work on a task. Every
/// `re.*` tool call on the task is checked against it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn analysis_authorisation_record(
    state: State<'_, AppState>,
    company_id: CompanyId,
    task_id: TaskId,
    purpose: AnalysisPurpose,
    statement: String,
    files: Vec<String>,
    rights_confirmed: bool,
) -> ApiResult<AnalysisAuthorisation> {
    let actor = state.owner.current().await?.actor();
    let auth = state
        .core
        .record_analysis_authorisation(
            &actor,
            company_id,
            task_id,
            purpose,
            &statement,
            &files,
            rights_confirmed,
        )
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("analysis_authorisation.record", "task")
                .id(task_id.to_string())
                .details(
                    json!({ "company_id": company_id, "purpose": purpose, "files": auth.files }),
                ),
        )
        .await;
    Ok(auth)
}

#[tauri::command]
pub async fn analysis_authorisation_revoke(
    state: State<'_, AppState>,
    company_id: CompanyId,
    task_id: TaskId,
) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    let revoked = state
        .core
        .revoke_analysis_authorisation(&actor, company_id, task_id)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("analysis_authorisation.revoke", "task")
                .id(task_id.to_string())
                .details(json!({ "company_id": company_id, "revoked": revoked })),
        )
        .await;
    Ok(revoked)
}

#[tauri::command]
pub async fn analysis_authorisation_get(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<Option<AnalysisAuthorisation>> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .analysis_authorisation(task_id)
        .await?)
}
