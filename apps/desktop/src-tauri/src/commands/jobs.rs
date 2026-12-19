//! Job profiles (aai-jobs). Reading is open; creating, cloning, editing and
//! deleting custom profiles is done as the signed-in session (the library
//! authorises it) and audited.
//!
//! Hiring from a profile is not connected yet: it needs staffing eligibility
//! over the connected pool and the recruiter flow Batch B builds (§2.15, §3.5).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::CompanyId;
use aai_jobs::{JobProfile, JobSpec, PolicyFlag};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

const HIRING: &str = "Hiring from a job profile";

#[tauri::command]
pub async fn job_profiles_list(state: State<'_, AppState>) -> ApiResult<Vec<JobProfile>> {
    Ok(state.core.jobs.list().await?)
}

#[tauri::command]
pub async fn job_profile_get(state: State<'_, AppState>, id: String) -> ApiResult<JobProfile> {
    Ok(state.core.jobs.get(&id).await?)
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
    let company = state.core.org.get_company(company_id).await?;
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
pub async fn job_known_tools(_state: State<'_, AppState>) -> ApiResult<KnownTools> {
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

#[tauri::command]
pub async fn job_hire_models(
    _state: State<'_, AppState>,
    _profile_id: String,
    _company_id: CompanyId,
    _department_id: Option<String>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(HIRING))
}

#[tauri::command]
pub async fn job_hire_preview(
    _state: State<'_, AppState>,
    _profile_id: String,
    _company_id: CompanyId,
    _department_id: Option<String>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(HIRING))
}

#[tauri::command]
pub async fn job_hire_confirm(_state: State<'_, AppState>, _request: Value) -> ApiResult<Value> {
    Err(ApiError::not_connected(HIRING))
}

#[tauri::command]
pub async fn job_hire_proposals_list(
    _state: State<'_, AppState>,
    _company_id: CompanyId,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(HIRING))
}

#[tauri::command]
pub async fn job_hire_proposal_decide(
    _state: State<'_, AppState>,
    _id: String,
    _decision: Value,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(HIRING))
}
