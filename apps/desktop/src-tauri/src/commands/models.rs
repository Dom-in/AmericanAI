use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_app::local_detect::LocalFinding;
use aai_app::model_probe::ProbeRun;
use aai_app::{LocalProbe, ModelEntry};
use aai_core::id::AccountId;
use aai_gateway::{DiscoveryReport, ModelOverrides, ProviderKind};
use aai_models::{ProbeConfig, ProbeReport};
use aai_security::Action;
use serde_json::json;
use tauri::State;

/// Ask the account which models it offers and sync the registry and the
/// model catalogue from that listing. A failed listing is recorded in the
/// catalogue (nothing is removed) and returned as the error. The connection
/// test is `test_connection`.
#[tauri::command]
pub async fn models_discover(
    state: State<'_, AppState>,
    account_id: AccountId,
) -> ApiResult<DiscoveryReport> {
    Ok(state
        .app_action(Action::AccountManage)
        .await?
        .discover_and_catalog(account_id)
        .await?
        .0)
}

#[tauri::command]
pub async fn models_list(
    state: State<'_, AppState>,
    account_id: Option<AccountId>,
) -> ApiResult<Vec<ModelEntry>> {
    Ok(state.signed_in().await?.model_catalog(account_id).await?)
}

/// Register a model id the provider does not list.
#[tauri::command]
pub async fn model_add_manual(
    state: State<'_, AppState>,
    account_id: AccountId,
    model_id: String,
) -> ApiResult<()> {
    Ok(state
        .app_action(Action::AccountManage)
        .await?
        .add_manual_model(account_id, &model_id)
        .await?)
}

#[tauri::command]
pub async fn model_set_overrides(
    state: State<'_, AppState>,
    account_id: AccountId,
    model_id: String,
    overrides: ModelOverrides,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .app_action(Action::AccountManage)
        .await?
        .correct_model(&actor, account_id, &model_id, &overrides)
        .await?)
}

/// Probe one local model server (at `base_url`, or its default address). Creates nothing.
#[tauri::command]
pub async fn local_probe(
    state: State<'_, AppState>,
    provider: ProviderKind,
    base_url: Option<String>,
) -> ApiResult<LocalProbe> {
    Ok(state
        .signed_in()
        .await?
        .probe_local(provider, base_url)
        .await?)
}

/// Probe every local provider at its default address.
#[tauri::command]
pub async fn local_probe_all(state: State<'_, AppState>) -> ApiResult<Vec<LocalProbe>> {
    Ok(state.signed_in().await?.probe_all_local().await?)
}

/// Detect local model servers on this computer's fixed port list. Only on
/// the owner's request; creates nothing.
#[tauri::command]
pub async fn local_detect(state: State<'_, AppState>) -> ApiResult<Vec<LocalFinding>> {
    Ok(state.signed_in().await?.detect_local().await?)
}

/// Run the capability probe (tools, JSON, context, speed) for one local
/// model. Only loopback servers are probed; for a cloud model the answer is
/// "not run" and nothing is sent. Made as the signed-in session and audited.
#[tauri::command]
pub async fn model_probe_run(
    state: State<'_, AppState>,
    account_id: AccountId,
    model_id: String,
    config: Option<ProbeConfig>,
) -> ApiResult<ProbeRun> {
    let actor = state.owner.current().await?.actor();
    let config = config.unwrap_or_default();
    let run = state
        .core
        .probe_model(account_id, &model_id, &config)
        .await?;
    let outcome = match &run {
        ProbeRun::Ran { report } => json!({
            "tools": report.checks.tools.verdict,
            "structured_output": report.checks.structured_output.verdict,
            "context_passed": report.checks.context.passed_tokens,
            "tokens_per_sec": report.checks.speed.tokens_per_sec,
        }),
        ProbeRun::NotRun { refusal, .. } => json!({ "not_run": refusal }),
    };
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("model.probe.run", "model")
                .id(&model_id)
                .details(json!({ "account_id": account_id, "config": config, "outcome": outcome })),
        )
        .await;
    Ok(run)
}

/// The latest probe of every probed model.
#[tauri::command]
pub async fn model_probe_results(state: State<'_, AppState>) -> ApiResult<Vec<ProbeReport>> {
    Ok(state.signed_in().await?.probe_results().await?)
}
