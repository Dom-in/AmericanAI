//! What each employee may do without asking (aai-app `unasked`).

use crate::error::ApiResult;
use crate::save_dialog::{self, SavedFile};
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_app::unasked::export::{ExportTexts, render};
use aai_app::unasked::{Ability, UnaskedView};
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId};
use serde_json::json;
use tauri::{State, Window};

/// What an employee does alone, asks for and may never do, as the gatekeeper
/// of the tools decides it now.
#[tauri::command]
pub async fn unasked_view(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<UnaskedView> {
    let core = state.reading(Readable::Employee(employee_id)).await?;
    Ok(core.unasked_view(employee_id).await?)
}

/// Give an employee an ability or take it back.
#[tauri::command]
pub async fn unasked_set(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    ability: Ability,
    on: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .unasked_set(&actor, employee_id, ability, on)
        .await?;
    Ok(())
}

/// Set when an employee asks the owner; `None` leaves it to the company.
/// Only stricter than the company's own setting.
#[tauri::command]
pub async fn unasked_set_rule(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    rule: Option<ApprovalPolicy>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .unasked_set_rule(&actor, employee_id, rule)
        .await?;
    Ok(())
}

/// Save the list of a company's employees where the person chooses. The file
/// is built before the dialog opens; the webview passes no path.
#[tauri::command]
pub async fn unasked_save(
    window: Window,
    state: State<'_, AppState>,
    company_id: CompanyId,
    texts: ExportTexts,
    offset_minutes: i32,
) -> ApiResult<Option<SavedFile>> {
    let actor = state.owner.current().await?.actor();
    let core = state.reading(Readable::Company(company_id)).await?;
    let data = core.unasked_export(&actor, company_id).await?;
    let file = render(&data, &texts, chrono::Utc::now(), offset_minutes)?;
    let saved = save_dialog::save(
        &window,
        &file.suggested_name,
        ("Markdown", "md"),
        file.contents,
    )
    .await?;
    if saved.is_some() {
        let record = ChangeRecord::new("permissions_saved", "company")
            .id(company_id)
            .company(company_id)
            .details(json!({ "employees": data.employees.len() }));
        state.core.record_change(&actor, record).await;
    }
    Ok(saved)
}
