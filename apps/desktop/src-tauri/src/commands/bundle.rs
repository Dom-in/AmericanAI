//! Exporting and importing a company setup (aai-bundle). Import is two
//! steps: a preview (kept here, in the command layer, until applied or the
//! app closes) and an apply by the signed-in person. Both directions are
//! recorded in the audit trail.

use crate::error::{ApiError, ApiResult};
use crate::save_dialog;
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_bundle::{ImportPlan, ImportReport, InputRequest};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_security::Action;
use serde::Serialize;
use serde_json::json;
use tauri::{State, Window};

#[derive(Debug, Clone, Serialize)]
pub struct ExportedSetup {
    pub json: String,
    pub notes: Vec<String>,
    /// The Knowledge Base documents: how many, and which are not in it.
    pub documents: aai_bundle::ExportedDocuments,
}

#[tauri::command]
pub async fn bundle_export(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<ExportedSetup> {
    let actor = state.owner.current().await?.actor();
    let core = state
        .reading(aai_app::Readable::Company(company_id))
        .await?;
    // Only the documents this person may open.
    let shown = core.knowledge_shown(&actor, company_id).await?;
    let outcome = core.bundle.export_company_shown(company_id, shown).await?;
    let json = aai_bundle::to_json(&outcome.bundle)?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("bundle_exported", "company")
                .id(company_id)
                .company(company_id)
                .details(json!({ "documents": outcome.documents.included })),
        )
        .await;
    Ok(ExportedSetup {
        json,
        notes: outcome.notes,
        documents: outcome.documents,
    })
}

/// A saved setup file, and what it does not hold as the company has it.
#[derive(Debug, Clone, Serialize)]
pub struct SavedSetup {
    pub name: String,
    pub notes: Vec<String>,
}

/// Export a company's setup and save it where the person says, in the system
/// dialog. `None` when they cancel.
#[tauri::command]
pub async fn bundle_export_file(
    window: Window,
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Option<SavedSetup>> {
    let core = state
        .reading(aai_app::Readable::Company(company_id))
        .await?;
    let name = core.org.get_company(company_id).await?.name;
    let setup = bundle_export(state.clone(), company_id).await?;
    let suggested = format!("{}.json", file_stem(&name));
    let saved = save_dialog::save(&window, &suggested, ("JSON", "json"), setup.json).await?;
    Ok(saved.map(|file| SavedSetup {
        name: file.name,
        notes: setup.notes,
    }))
}

/// The company's name as a file name every system takes.
fn file_stem(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(60)
        .collect();
    let plain = plain.trim_matches('-');
    if plain.is_empty() { "company" } else { plain }.to_string()
}

/// A previewed import, waiting to be adjusted and applied.
#[derive(Debug, Clone, Serialize)]
pub struct PlanView {
    pub plan_id: u64,
    pub plan: ImportPlan,
    /// One per placeholder of an item still included: what the owner must
    /// (or may) fill in. Supplied values themselves stay in the backend.
    pub inputs: Vec<InputRequest>,
    /// Keys of required inputs that have no value yet; apply refuses until
    /// this is empty.
    pub missing_inputs: Vec<String>,
}

impl PlanView {
    pub fn new(plan_id: u64, plan: &ImportPlan) -> Self {
        Self {
            plan_id,
            inputs: plan.inputs(),
            missing_inputs: plan.missing_inputs(),
            plan: plan.clone(),
        }
    }
}

fn not_found(id: u64) -> ApiError {
    ApiError::keyed(
        CoreError::not_found("import preview", id),
        "bundle.preview_not_found",
    )
}

#[tauri::command]
pub async fn bundle_preview(state: State<'_, AppState>, json: String) -> ApiResult<PlanView> {
    state.app_action(Action::CompanyCreate).await?;
    let plan = state.core.bundle.preview_text(&json).await?;
    let plan_id = state.bundle_plans.lock().await.insert(plan.clone());
    Ok(PlanView::new(plan_id, &plan))
}

async fn edit(
    state: &AppState,
    plan_id: u64,
    f: impl FnOnce(&mut ImportPlan) -> aai_bundle::BundleResult<()>,
) -> ApiResult<PlanView> {
    state.app_action(Action::CompanyCreate).await?;
    let mut plans = state.bundle_plans.lock().await;
    let plan = plans.get_mut(plan_id).ok_or_else(|| not_found(plan_id))?;
    f(plan)?;
    Ok(PlanView::new(plan_id, plan))
}

#[tauri::command]
pub async fn bundle_set_value(
    state: State<'_, AppState>,
    plan_id: u64,
    key: String,
    value: String,
) -> ApiResult<PlanView> {
    edit(&state, plan_id, |p| p.set_value(&key, value)).await
}

#[tauri::command]
pub async fn bundle_exclude(
    state: State<'_, AppState>,
    plan_id: u64,
    key: String,
) -> ApiResult<PlanView> {
    edit(&state, plan_id, |p| p.exclude(&key)).await
}

#[tauri::command]
pub async fn bundle_rename(
    state: State<'_, AppState>,
    plan_id: u64,
    name: String,
) -> ApiResult<PlanView> {
    edit(&state, plan_id, |p| p.set_company_name(name)).await
}

/// Accept one looser permission of the preview (a ticked row on the review
/// screen); there is no "accept all". Only a signed-in person may, it needs
/// `policy.change`, and it is recorded in the audit trail.
#[tauri::command]
pub async fn bundle_accept_permission(
    state: State<'_, AppState>,
    plan_id: u64,
    change_id: String,
) -> ApiResult<PlanView> {
    let actor = state.owner.current().await?.actor();
    let mut plans = state.bundle_plans.lock().await;
    let plan = plans.get_mut(plan_id).ok_or_else(|| not_found(plan_id))?;
    state
        .core
        .accept_import_permission(&actor, plan, &change_id)
        .await?;
    Ok(PlanView::new(plan_id, plan))
}

/// Create the company from the preview. Everything imported starts paused,
/// disabled or offline.
#[tauri::command]
pub async fn bundle_apply(state: State<'_, AppState>, plan_id: u64) -> ApiResult<ImportReport> {
    let actor = state.owner.current().await?.actor();
    let aai_security::Actor::Human(human) = &actor else {
        return Err(ApiError::keyed(
            CoreError::PermissionDenied("an import is applied by a signed-in person".into()),
            "bundle.human_only",
        ));
    };
    let mut plan = state
        .bundle_plans
        .lock()
        .await
        .take(plan_id)
        .ok_or_else(|| not_found(plan_id))?;
    plan.set_author(state.core.knowledge_author(&actor, human).await);
    let report = state.core.bundle.apply(&plan, human).await?;
    // A file from before job rules were kept does not carry them.
    if let Err(e) = state.core.keep_job_rules().await {
        tracing::error!(error = %e, "could not give imported employees the approval rule of their job");
    }
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("bundle_imported", "company").details(json!({
                "company_name": plan.company_name,
                "documents": report.documents.len(),
            })),
        )
        .await;
    Ok(report)
}
