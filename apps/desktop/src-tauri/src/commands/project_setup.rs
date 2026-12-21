//! Project setup per connected repository: detection, the check plan,
//! build settings, prerequisites and the employees' rules pack
//! (aai-projectkit via `aai_app::project_setup`). Repository content is data:
//! it is parsed or fenced, never followed.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::project_setup::{
    ProjectBuildSettings, ProjectCheckPlan, ProjectPlanRecord, ProjectPrereqReport,
    ProjectRulesPack, ProjectSetupView,
};
use aai_git::RepositoryId;
use tauri::State;

#[tauri::command]
pub async fn project_setup_get(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<ProjectSetupView> {
    Ok(state
        .reading(Readable::Repository(repository_id))
        .await?
        .project_setup_get(repository_id)
        .await?)
}

/// Re-detect now. The owner's plan edit stays in force.
#[tauri::command]
pub async fn project_setup_detect(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<ProjectSetupView> {
    state.reading(Readable::Repository(repository_id)).await?;
    Ok(state.core.project_setup_detect(repository_id).await?)
}

/// A stale `revision` fails with `conflict`: reload and edit again.
#[tauri::command]
pub async fn project_plan_save(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    plan: ProjectCheckPlan,
    revision: i64,
) -> ApiResult<ProjectPlanRecord> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .project_plan_save(&actor, repository_id, plan, revision)
        .await?)
}

#[tauri::command]
pub async fn project_plan_reset(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<ProjectPlanRecord> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.project_plan_reset(&actor, repository_id).await?)
}

#[tauri::command]
pub async fn project_build_settings_set(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
    settings: ProjectBuildSettings,
) -> ApiResult<ProjectBuildSettings> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .project_build_settings_set(&actor, repository_id, settings)
        .await?)
}

#[tauri::command]
pub async fn project_prereqs_check(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<ProjectPrereqReport> {
    Ok(state
        .reading(Readable::Repository(repository_id))
        .await?
        .project_prereqs_check(repository_id)
        .await?)
}

#[tauri::command]
pub async fn project_preview_rules(
    state: State<'_, AppState>,
    repository_id: RepositoryId,
) -> ApiResult<ProjectRulesPack> {
    Ok(state
        .reading(Readable::Repository(repository_id))
        .await?
        .project_preview_rules(repository_id)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings form's JSON (`BuildSettings` in types.ts) parses as sent.
    #[test]
    fn build_settings_from_the_form_parse() {
        let s: ProjectBuildSettings = serde_json::from_str(
            r#"{"target_dir":"E:\\builds","max_parallel_builds":2,"min_free_disk_gb":20}"#,
        )
        .unwrap();
        assert_eq!(s.max_parallel_builds, 2);
        assert!(s.validate().is_ok());
    }
}
