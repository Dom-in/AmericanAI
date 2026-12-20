//! Skills learned from work (aai-skills proposals) and skill upkeep. The
//! skill service checks who may decide; approving also installs a package,
//! so it is authorised and recorded as a package install first, like any
//! other skill install.
//!
//! `skill_save_run` drafts a proposal from one finished run's recorded tool
//! calls and its task's evidence (`AppCore::skill_save_run`); it installs
//! nothing until the owner approves the proposal.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::automations::skill_schedule::{SkillSchedule, SkillScheduleRequest};
use aai_app::change_audit::ChangeRecord;
use aai_skills::{
    CuratorConfig, CuratorOutcome, CuratorPlan, ProposalApproval, ProposalInstalled, ProposalState,
    ProposeResult, RequirementReport, ScopeSet, SkillProposal, SkillRef, SkillUpkeep, SystemHost,
};
use serde_json::json;
use tauri::State;

#[tauri::command]
pub async fn skill_proposals_list(
    state: State<'_, AppState>,
    filter: Option<ProposalState>,
) -> ApiResult<Vec<SkillProposal>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .skills
        .skill_proposals(filter)
        .await?)
}

#[tauri::command]
pub async fn skill_proposal_get(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<SkillProposal> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .skills
        .skill_proposal(&id)
        .await?)
}

#[tauri::command]
pub async fn skill_proposal_edit(
    state: State<'_, AppState>,
    id: String,
    revision: i64,
    skill_md: String,
) -> ApiResult<SkillProposal> {
    let actor = state.owner.current().await?.actor();
    let p = state
        .core
        .skills
        .edit_skill_proposal(&actor, &id, revision, &skill_md)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("skill.proposal.edit", "skill_proposal").id(&id),
        )
        .await;
    Ok(p)
}

#[tauri::command]
pub async fn skill_proposal_approve(
    state: State<'_, AppState>,
    id: String,
    approval: ProposalApproval,
) -> ApiResult<ProposalInstalled> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .security
        .require_and_record(
            &actor,
            aai_security::Action::PackageInstall,
            &aai_security::Resource::App,
            json!({ "skills": "approve learned skill", "proposal_id": id }),
        )
        .await?;
    Ok(state
        .core
        .skills
        .approve_skill_proposal(&actor, &id, approval)
        .await?)
}

#[tauri::command]
pub async fn skill_proposal_reject(
    state: State<'_, AppState>,
    id: String,
    reason: String,
) -> ApiResult<SkillProposal> {
    let actor = state.owner.current().await?.actor();
    let p = state
        .core
        .skills
        .reject_skill_proposal(&actor, &id, &reason)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("skill.proposal.reject", "skill_proposal")
                .id(&id)
                .details(json!({ "reason": reason })),
        )
        .await;
    Ok(p)
}

#[tauri::command]
pub async fn skill_save_run(
    state: State<'_, AppState>,
    run_id: aai_core::id::RunId,
    suggested_name: String,
) -> ApiResult<ProposeResult> {
    let actor = state.owner.current().await?.actor();
    let result = state
        .core
        .skill_save_run(&actor, run_id, &suggested_name)
        .await?;
    if result.created {
        state
            .core
            .record_change(
                &actor,
                ChangeRecord::new("skill.proposal.save_run", "skill_proposal")
                    .id(&result.proposal.id)
                    .details(json!({ "run_id": run_id.to_string() })),
            )
            .await;
    }
    Ok(result)
}

/// Have an employee follow an approved skill on a schedule. Created switched
/// off; authorised and audited by `AppCore` like any new automation.
#[tauri::command]
pub async fn skill_schedule_create(
    state: State<'_, AppState>,
    request: SkillScheduleRequest,
) -> ApiResult<SkillSchedule> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_schedule_create(&actor, &request).await?)
}

/// What skill upkeep would change now (dry run; nothing is applied).
#[tauri::command]
pub async fn skill_curator_plan(
    state: State<'_, AppState>,
    config: Option<CuratorConfig>,
) -> ApiResult<CuratorPlan> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .skills
        .curator_plan(config.unwrap_or_default(), aai_core::now())
        .await?)
}

#[tauri::command]
pub async fn skill_curator_apply(
    state: State<'_, AppState>,
    plan: CuratorPlan,
) -> ApiResult<CuratorOutcome> {
    let actor = state.owner.current().await?.actor();
    let outcome = state.core.skills.apply_curator_plan(&actor, &plan).await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("skill.curator.apply", "skills")
                .details(json!({ "applied": outcome.applied.len() })),
        )
        .await;
    Ok(outcome)
}

#[tauri::command]
pub async fn skill_upkeep(state: State<'_, AppState>) -> ApiResult<Vec<SkillUpkeep>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .skills
        .skill_upkeep()
        .await?)
}

/// Whether this computer has what the skills in `scope` need.
#[tauri::command]
pub async fn skill_requirements(
    state: State<'_, AppState>,
    scope: ScopeSet,
) -> ApiResult<Vec<(SkillRef, RequirementReport)>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .skills
        .check_requirements_for(&scope, &SystemHost)
        .await?)
}
