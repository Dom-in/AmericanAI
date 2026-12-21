//! Companies, their organisation and employees.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::admin::EmployeeComeback;
use aai_app::company_delete::{
    CompanyDeletion, CompanyDeletionPreview, DeletedCompany, RunningPiece,
};
use aai_app::{CompanyOverview, EmployeeProfileView, OrgView};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_org::{
    Comeback, Company, CompanyPatch, CompanyTemplate, Department, Employee, EmployeePatch,
    EmploymentStatus, InstantiatedCompany, NewCompany, NewDepartment, NewEmployee, TemplateOptions,
    TemplateSummary, templates,
};
use tauri::State;

/// The built-in company templates, for the picker.
#[tauri::command]
pub fn company_templates() -> Vec<TemplateSummary> {
    templates::catalog()
}

/// One template in full: every department and role it would create.
#[tauri::command]
pub fn company_template(id: String) -> ApiResult<CompanyTemplate> {
    Ok(templates::find(&id).ok_or(aai_org::OrgError::TemplateNotFound(id))?)
}

#[tauri::command]
pub async fn companies_list(state: State<'_, AppState>) -> ApiResult<Vec<Company>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.companies_for(&actor).await?)
}

#[tauri::command]
pub async fn company_create(state: State<'_, AppState>, company: NewCompany) -> ApiResult<Company> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_create_company(&actor, company).await?)
}

#[tauri::command]
pub async fn company_create_from_template(
    state: State<'_, AppState>,
    template_id: String,
    options: TemplateOptions,
) -> ApiResult<InstantiatedCompany> {
    let actor = state.owner.current().await?.actor();
    let created = state
        .core
        .admin_create_company_from_template(&actor, &template_id, options)
        .await?;
    // The template's skills for its roles, and its repository defaults for a
    // matching repository already connected (aai_app::repos). The company
    // exists either way; what could not be applied is logged.
    match state
        .core
        .apply_template_extras(&actor, &template_id, &created)
        .await
    {
        Ok(report) => {
            for (repo, reason) in &report.repositories_failed {
                tracing::warn!(%repo, %reason, "template repository defaults were not applied");
            }
            if !report.skills_to_download.is_empty() {
                tracing::info!(skills = ?report.skills_to_download, "the template suggests marketplace skills that are not downloaded");
            }
            if !report.roles_missing.is_empty() {
                tracing::warn!(roles = ?report.roles_missing, "template roles for skills were not hired");
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "template skills and repository defaults were not applied")
        }
    }
    Ok(created)
}

#[tauri::command]
pub async fn company_update(
    state: State<'_, AppState>,
    id: CompanyId,
    patch: CompanyPatch,
) -> ApiResult<Company> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_update_company(&actor, id, patch).await?)
}

/// What deleting the company would remove and keep, for the confirmation.
#[tauri::command]
pub async fn company_delete_preview(
    state: State<'_, AppState>,
    id: CompanyId,
) -> ApiResult<CompanyDeletionPreview> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_delete_preview(&actor, id).await?)
}

/// Stop everything of the company; returns what has not ended yet.
#[tauri::command]
pub async fn company_delete_stop(
    state: State<'_, AppState>,
    id: CompanyId,
) -> ApiResult<Vec<RunningPiece>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_delete_stop(&actor, id).await?)
}

/// Delete the company for good. `typed_name` is what the owner typed.
#[tauri::command]
pub async fn company_delete(
    state: State<'_, AppState>,
    id: CompanyId,
    typed_name: String,
) -> ApiResult<CompanyDeletion> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_delete(&actor, id, &typed_name).await?)
}

/// Companies that were deleted, for the records that still name them.
#[tauri::command]
pub async fn deleted_companies_list(state: State<'_, AppState>) -> ApiResult<Vec<DeletedCompany>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.deleted_companies(&actor).await?)
}

#[tauri::command]
pub async fn company_overview(
    state: State<'_, AppState>,
    id: CompanyId,
) -> ApiResult<CompanyOverview> {
    Ok(state
        .reading(Readable::Company(id))
        .await?
        .company_overview(id)
        .await?)
}

/// Org chart, departments and every employee with their current activity.
#[tauri::command]
pub async fn org_view(
    state: State<'_, AppState>,
    company_id: CompanyId,
    include_retired: bool,
) -> ApiResult<OrgView> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .org_view(company_id, include_retired)
        .await?)
}

#[tauri::command]
pub async fn department_create(
    state: State<'_, AppState>,
    department: NewDepartment,
) -> ApiResult<Department> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_create_department(&actor, department)
        .await?)
}

#[tauri::command]
pub async fn employee_profile(
    state: State<'_, AppState>,
    id: EmployeeId,
) -> ApiResult<EmployeeProfileView> {
    Ok(state
        .reading(Readable::Employee(id))
        .await?
        .employee_profile(id)
        .await?)
}

#[tauri::command]
pub async fn employee_hire(
    state: State<'_, AppState>,
    employee: NewEmployee,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_hire_employee(&actor, employee).await?)
}

#[tauri::command]
pub async fn employee_update(
    state: State<'_, AppState>,
    id: EmployeeId,
    patch: EmployeePatch,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_update_employee(&actor, id, patch).await?)
}

/// Change an employee's status (for example suspend). The organisation's
/// transition table decides whether the change is allowed.
#[tauri::command]
pub async fn employee_set_status(
    state: State<'_, AppState>,
    id: EmployeeId,
    status: EmploymentStatus,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_set_employee_status(&actor, id, status)
        .await?)
}

#[tauri::command]
pub async fn employee_reinstate(state: State<'_, AppState>, id: EmployeeId) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_reinstate_employee(&actor, id).await?)
}

/// What bringing a retired employee back would find; changes nothing.
#[tauri::command]
pub async fn employee_comeback(
    state: State<'_, AppState>,
    id: EmployeeId,
) -> ApiResult<EmployeeComeback> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.employee_comeback(&actor, id).await?)
}

/// Bring a retired employee back, paused until the owner resumes them.
#[tauri::command]
pub async fn employee_bring_back(
    state: State<'_, AppState>,
    id: EmployeeId,
    how: Comeback,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_bring_back_employee(&actor, id, how)
        .await?)
}

#[tauri::command]
pub async fn employee_retire(state: State<'_, AppState>, id: EmployeeId) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_retire_employee(&actor, id).await?)
}

/// `manager_id: null` detaches the employee from any manager.
#[tauri::command]
pub async fn employee_change_manager(
    state: State<'_, AppState>,
    id: EmployeeId,
    manager_id: Option<EmployeeId>,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_change_manager(&actor, id, manager_id)
        .await?)
}

/// `department_id: null` unassigns the employee from their department.
#[tauri::command]
pub async fn employee_move_department(
    state: State<'_, AppState>,
    id: EmployeeId,
    department_id: Option<DepartmentId>,
) -> ApiResult<Employee> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_move_department(&actor, id, department_id)
        .await?)
}
