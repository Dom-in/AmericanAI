//! Saved test inputs for skills. Reads show the companies the signed-in person
//! may view; saving, trying and rating are authorised and audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::extensions::skill_tests::{
    SkillTestRunView, SkillTestStarted, SkillTestView, SkillTester,
};
use aai_core::id::EmployeeId;
use aai_skills::{SkillTest, SkillTestInput, TestVerdict};
use tauri::State;

#[tauri::command]
pub async fn skill_tests(
    state: State<'_, AppState>,
    package_id: String,
    skill: String,
) -> ApiResult<Vec<SkillTestView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_tests(&actor, &package_id, &skill).await?)
}

/// Employees who hold the skill's permission.
#[tauri::command]
pub async fn skill_testers(
    state: State<'_, AppState>,
    package_id: String,
    skill: String,
) -> ApiResult<Vec<SkillTester>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_testers(&actor, &package_id, &skill)
        .await?)
}

#[tauri::command]
pub async fn skill_test_save(
    state: State<'_, AppState>,
    package_id: String,
    skill: String,
    id: Option<String>,
    input: SkillTestInput,
) -> ApiResult<SkillTest> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_test_save(&actor, &package_id, &skill, id.as_deref(), input)
        .await?)
}

#[tauri::command]
pub async fn skill_test_delete(state: State<'_, AppState>, id: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_test_delete(&actor, &id).await?)
}

/// Give the test to an employee as an ordinary task and start it.
#[tauri::command]
pub async fn skill_test_start(
    state: State<'_, AppState>,
    id: String,
    employee_id: EmployeeId,
) -> ApiResult<SkillTestStarted> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_test_start(&actor, &id, employee_id)
        .await?)
}

#[tauri::command]
pub async fn skill_test_judge(
    state: State<'_, AppState>,
    run_id: String,
    verdict: Option<TestVerdict>,
) -> ApiResult<SkillTestRunView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_test_judge(&actor, &run_id, verdict)
        .await?)
}
