//! The Testing page: recorded test runs of a company. Nothing here takes a
//! result; `AppCore` authorises every call for the signed-in user.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::test_runs::{
    TestRepository, TestRunCode, TestRunDetail, TestRunId, TestRunPage, TestRunQuery, TestRunView,
};
use aai_core::id::CompanyId;
use tauri::State;

/// One page of test runs, newest first, without output.
#[tauri::command]
pub async fn test_runs_list(
    state: State<'_, AppState>,
    query: TestRunQuery,
) -> ApiResult<TestRunPage> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.test_runs(&actor, query).await?)
}

/// One run with its output.
#[tauri::command]
pub async fn test_run_get(
    state: State<'_, AppState>,
    run_id: TestRunId,
) -> ApiResult<TestRunDetail> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.test_run(&actor, run_id).await?)
}

/// Whether the code each run tested is still the same. Reads the files.
#[tauri::command]
pub async fn test_runs_code(
    state: State<'_, AppState>,
    run_ids: Vec<TestRunId>,
) -> ApiResult<Vec<TestRunCode>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.test_runs_code(&actor, &run_ids).await?)
}

/// The repositories whose tests can be started for a company.
#[tauri::command]
pub async fn test_run_repositories(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<TestRepository>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.test_run_repositories(&actor, company_id).await?)
}

/// Record a passed run as evidence for one acceptance criterion (from 0).
#[tauri::command]
pub async fn test_run_use_as_proof(
    state: State<'_, AppState>,
    run_id: TestRunId,
    criterion: u32,
) -> ApiResult<TestRunView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .test_run_use_as_proof(&actor, run_id, criterion)
        .await?)
}
