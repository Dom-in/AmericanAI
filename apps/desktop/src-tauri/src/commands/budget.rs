//! Spending caps and budget incidents (aai-budget). A read covers the
//! companies the signed-in person may view; every change is authorised by the gate from the signed-in session's actor and
//! the audit data it returns is written to the audit trail.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_budget::{
    Cap, CapChange, CapId, CapReading, Incident, IncidentId, Limit, Metric, Period, Resolution,
    Scope, SpendWarning,
};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use serde_json::json;
use tauri::State;

/// The company asked for, when the signed-in person may view it (else
/// refused and audited), or every company they may view.
async fn companies(state: &AppState, company_id: Option<CompanyId>) -> ApiResult<Vec<CompanyId>> {
    Ok(match company_id {
        Some(c) => {
            state.reading(Readable::Company(c)).await?;
            vec![c]
        }
        None => {
            let actor = state.owner.current().await?.actor();
            state
                .core
                .companies_for(&actor)
                .await?
                .into_iter()
                .map(|c| c.id)
                .collect()
        }
    })
}

/// Caps of one company, or of every company.
#[tauri::command]
pub async fn budget_caps(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<Cap>> {
    let mut out = Vec::new();
    for c in companies(&state, company_id).await? {
        out.extend(state.core.budget.caps(c).await?);
    }
    Ok(out)
}

/// Every cap that applies to a company or employee, with its use this period.
#[tauri::command]
pub async fn budget_status(
    state: State<'_, AppState>,
    company_id: CompanyId,
    employee_id: Option<EmployeeId>,
) -> ApiResult<Vec<CapReading>> {
    let core = match employee_id {
        // The employee's company decides; `status` keeps to the employee's caps.
        Some(e) if state.core.org.get_employee(e).await?.company_id == company_id => {
            state.reading(Readable::Employee(e)).await?
        }
        Some(_) => {
            return Err(aai_core::CoreError::Invalid(
                "the employee does not work for this company".into(),
            )
            .into());
        }
        None => state.reading(Readable::Company(company_id)).await?,
    };
    Ok(core.budget.status(company_id, employee_id).await?)
}

/// Money caps whose known spend this period reached 70% or 85%, not closed
/// yet, for one company or every company the person may view.
#[tauri::command]
pub async fn budget_spend_warnings(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<SpendWarning>> {
    let mut out = Vec::new();
    for c in companies(&state, company_id).await? {
        out.extend(state.core.budget.spend_warnings(c).await?);
    }
    Ok(out)
}

/// Close a spend warning's notice for this period. Changes no limit; the
/// gate authorises the signed-in person (a manager or above of the company).
#[tauri::command]
pub async fn budget_dismiss_spend_warning(
    state: State<'_, AppState>,
    cap_id: CapId,
    period_start: chrono::DateTime<chrono::Utc>,
    threshold: u32,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .budget
        .dismiss_spend_warning(cap_id, period_start, threshold, &actor)
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn budget_set_cap(
    state: State<'_, AppState>,
    scope: Scope,
    period: Period,
    limit: Limit,
) -> ApiResult<CapChange> {
    let actor = state.owner.current().await?.actor();
    let change = state
        .core
        .budget
        .set_cap(scope, period, limit, &actor)
        .await?;
    state.core.record_budget_change(&actor, &change.audit).await;
    Ok(change)
}

#[tauri::command]
pub async fn budget_remove_cap(
    state: State<'_, AppState>,
    scope: Scope,
    period: Period,
    metric: Metric,
) -> ApiResult<Cap> {
    let actor = state.owner.current().await?.actor();
    let removal = state
        .core
        .budget
        .remove_cap(scope, period, metric, &actor)
        .await?;
    state
        .core
        .record_budget_change(&actor, &removal.audit)
        .await;
    Ok(removal.removed)
}

#[tauri::command]
pub async fn budget_set_allow_unpriced(
    state: State<'_, AppState>,
    company_id: CompanyId,
    allow: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    let audit = state
        .core
        .budget
        .set_allow_unpriced(company_id, allow, &actor)
        .await?;
    state.core.record_budget_change(&actor, &audit).await;
    Ok(())
}

#[tauri::command]
pub async fn budget_incidents(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
    open_only: bool,
) -> ApiResult<Vec<Incident>> {
    let mut out = Vec::new();
    for c in companies(&state, company_id).await? {
        out.extend(state.core.budget.incidents(c, open_only).await?);
    }
    out.sort_by_key(|i| std::cmp::Reverse(i.opened_at));
    Ok(out)
}

#[tauri::command]
pub async fn budget_resolve_incident(
    state: State<'_, AppState>,
    incident_id: IncidentId,
    choice: Resolution,
    note: Option<String>,
) -> ApiResult<Incident> {
    let actor = state.owner.current().await?.actor();
    let resolved = state
        .core
        .budget
        .resolve_incident(incident_id, choice, &actor, note)
        .await?;
    state
        .core
        .record_budget_change(&actor, &resolved.audit)
        .await;
    state.core.bus.publish(Event::new(
        EventKind::BudgetIncidentResolved,
        "A budget incident was resolved",
        json!({
            "incident_id": resolved.incident.id.to_string(),
            "company_id": resolved.incident.scope.company,
            "employee_id": resolved.incident.scope.employee,
        }),
    ));
    Ok(resolved.incident)
}
