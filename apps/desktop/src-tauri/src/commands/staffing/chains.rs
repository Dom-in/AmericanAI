//! The fallback block editor's commands: one employee's chain, checks,
//! proposals, saves (for the employee or the whole company) and undo, all
//! over the owner's connected pool.

use super::changed;
use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_core::id::EmployeeId;
use aai_staffing::{
    Chain, ChainProposal, EligibilityReport, ModelEligibility, ModelOption, ProposalPrefs,
    SaveResult, SkippedEmployee, StaffingError, StoredChain,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct ChainEmployee {
    pub id: EmployeeId,
    pub name: String,
    pub role_label: String,
}

/// An employee's saved chain, with the version to send back on save.
#[derive(Debug, Clone, Serialize)]
pub struct ChainContext {
    pub employee: ChainEmployee,
    pub chain: Option<Chain>,
    pub version: Option<i64>,
}

#[tauri::command]
pub async fn staffing_get_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<ChainContext> {
    let e = state
        .reading(Readable::Employee(employee_id))
        .await?
        .org
        .get_employee(employee_id)
        .await?;
    let stored = state.core.staffing.chain(employee_id).await?;
    Ok(ChainContext {
        employee: ChainEmployee {
            id: e.id,
            name: e.name,
            role_label: e.title,
        },
        version: stored.as_ref().map(|s| s.version),
        chain: stored.map(|s| s.chain),
    })
}

/// Where the editor's Save applies the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveScope {
    Employee,
    /// Every employed member of the employee's company, each checked on its own.
    Company,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChainSaved {
    #[serde(flatten)]
    pub result: SaveResult,
    /// The employee's chain version after the save (employee scope).
    pub version: Option<i64>,
}

#[tauri::command]
pub async fn staffing_save_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    chain: Chain,
    scope: SaveScope,
    expected_version: Option<i64>,
    // The owner saw the editor's warnings and keeps those models (employee
    // scope only; a company-wide apply stays strict for everyone else).
    accept_warnings: Option<bool>,
) -> ApiResult<ChainSaved> {
    let actor = state.owner.current().await?.actor();
    let pool = state.core.connected_pool().await?;
    let employee = state.core.org.get_employee(employee_id).await?;
    let note = "saved in the fallback editor";
    let mut chosen = Vec::new();
    let saved = match scope {
        SaveScope::Employee => {
            let own = Chain {
                employee_id,
                ..chain
            };
            match state
                .core
                .staffing
                .save_chain_accepting(
                    &actor,
                    employee_id,
                    &own,
                    expected_version,
                    note,
                    &pool,
                    accept_warnings.unwrap_or(false),
                )
                .await
            {
                Ok((stored, granted)) => {
                    chosen = granted;
                    ChainSaved {
                        result: SaveResult {
                            saved: 1,
                            skipped: Vec::new(),
                        },
                        version: Some(stored.version),
                    }
                }
                Err(e @ (StaffingError::ChainRejected(_) | StaffingError::Conflict(_))) => {
                    ChainSaved {
                        result: SaveResult {
                            saved: 0,
                            skipped: vec![SkippedEmployee {
                                employee_name: employee.name.clone(),
                                reason: e.to_string(),
                            }],
                        },
                        version: expected_version,
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        SaveScope::Company => {
            let ids: Vec<EmployeeId> = state
                .core
                .org
                .list_employees(employee.company_id, false)
                .await?
                .into_iter()
                .map(|e| e.id)
                .collect();
            let result = state
                .core
                .staffing
                .save_chain_for_many(&actor, &ids, &chain, note, &pool)
                .await?;
            let version = state
                .core
                .staffing
                .chain(employee_id)
                .await?
                .map(|c| c.version);
            ChainSaved { result, version }
        }
    };
    if saved.result.saved > 0 {
        changed(
            &state,
            &actor,
            "staffing.chain.save",
            format!("A fallback chain was saved for {}", employee.name),
            json!({
                "employee_id": employee_id,
                "scope": format!("{scope:?}"),
                "saved": saved.result.saved,
                // Models kept although warned, with the warning shown.
                "chosen_despite_warnings": chosen
                    .iter()
                    .map(|o| json!({ "model": o.model, "reason": o.reason }))
                    .collect::<Vec<_>>(),
            }),
        )
        .await;
    }
    Ok(saved)
}

#[tauri::command]
pub async fn staffing_propose_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<ChainProposal> {
    let pool = state
        .reading(Readable::Employee(employee_id))
        .await?
        .connected_pool()
        .await?;
    let stats = state.core.staffing_review_stats().await?;
    Ok(state
        .core
        .staffing
        .propose_chain(employee_id, &pool, &stats, &ProposalPrefs::default())
        .await?)
}

#[tauri::command]
pub async fn staffing_check_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    chain: Chain,
) -> ApiResult<EligibilityReport> {
    let pool = state
        .reading(Readable::Employee(employee_id))
        .await?
        .connected_pool()
        .await?;
    Ok(state
        .core
        .staffing
        .eligibility_report(employee_id, &chain, &pool)
        .await?)
}

#[tauri::command]
pub async fn staffing_model_options(state: State<'_, AppState>) -> ApiResult<Vec<ModelOption>> {
    let pool = state.signed_in().await?.connected_pool().await?;
    Ok(state.core.staffing.model_options(&pool).await?)
}

#[tauri::command]
pub async fn staffing_chain_history(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<StoredChain>> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .staffing
        .chain_history(employee_id)
        .await?)
}

#[tauri::command]
pub async fn staffing_revert_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    to_version: i64,
    expected_version: Option<i64>,
) -> ApiResult<StoredChain> {
    let actor = state.owner.current().await?.actor();
    let pool = state.core.connected_pool().await?;
    let stored = state
        .core
        .staffing
        .revert_chain(&actor, employee_id, to_version, expected_version, &pool)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.chain.revert",
        format!("A fallback chain was restored to version {to_version}"),
        json!({ "employee_id": employee_id, "to_version": to_version, "version": stored.version }),
    )
    .await;
    Ok(stored)
}

#[tauri::command]
pub async fn staffing_eligibility(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<ModelEligibility>> {
    let pool = state
        .reading(Readable::Employee(employee_id))
        .await?
        .connected_pool()
        .await?;
    Ok(state
        .core
        .staffing
        .eligibility_for(employee_id, &pool)
        .await?)
}
