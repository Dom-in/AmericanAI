//! The "New company" wizard's staffing commands: the connected pool,
//! checks and proposals for the CEO-to-be, and creating the company with
//! its boss.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::staffing::{BossChoice, CreateCompanyRequest, CreatedCompany};
use aai_core::{Event, EventKind};
use aai_staffing::{
    Chain, ChainProposal, ConnectionStatus, EligibilityReport, Position, Support, Tier,
};
use serde::Serialize;
use serde_json::json;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct PoolCapabilities {
    pub tools: Support,
    pub structured_output: Support,
    pub vision: Support,
}

/// One model on one connection, flattened for the "New company" wizard.
#[derive(Debug, Clone, Serialize)]
pub struct PoolItem {
    /// Stable id of the (connection, model) pair; also a valid chain block id.
    pub id: String,
    pub connection: aai_staffing::ConnectionKind,
    pub provider: String,
    pub provider_name: String,
    pub account_id: aai_core::id::AccountId,
    pub account_name: String,
    pub model_id: String,
    pub display_name: String,
    pub tier: Tier,
    pub status: ConnectionStatus,
    pub status_message: Option<String>,
    pub capabilities: PoolCapabilities,
    pub context_window: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolView {
    pub items: Vec<PoolItem>,
    pub checked_at: chrono::DateTime<chrono::Utc>,
}

/// A short id (FNV-1a over account and model) that fits a chain block id.
fn pool_item_id(account: &aai_core::id::AccountId, model: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in account.to_string().bytes().chain([0]).chain(model.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("pool-{h:016x}")
}

fn status_message(status: ConnectionStatus) -> Option<String> {
    match status {
        ConnectionStatus::Ready => None,
        ConnectionStatus::NeedsSignIn => {
            Some("The sign-in or key is missing or was rejected.".into())
        }
        ConnectionStatus::LimitReached => {
            Some("The usage limit or credit is used up for now.".into())
        }
        ConnectionStatus::Unavailable => {
            Some("The model is not in the latest listing, or the service is down.".into())
        }
        ConnectionStatus::Disabled => Some("The connection is turned off.".into()),
    }
}

/// Everything connected in the Agents tab, with tier and status.
#[tauri::command]
pub async fn staffing_connected_pool(state: State<'_, AppState>) -> ApiResult<PoolView> {
    let pool = state.signed_in().await?.connected_pool().await?;
    let items = pool
        .entries
        .into_iter()
        .map(|e| PoolItem {
            id: pool_item_id(&e.connection_id, &e.facts.key.model_id),
            connection: e.kind,
            provider: e.facts.key.provider.clone(),
            provider_name: e.provider_name,
            account_id: e.connection_id,
            account_name: e.connection_name,
            model_id: e.facts.key.model_id.clone(),
            display_name: e.facts.display_name.clone(),
            tier: e.tier,
            status: e.status,
            status_message: status_message(e.status),
            capabilities: PoolCapabilities {
                tools: e.facts.capabilities.tools,
                structured_output: e.facts.capabilities.structured_output,
                vision: e.facts.capabilities.vision,
            },
            context_window: e.facts.context_window,
        })
        .collect();
    Ok(PoolView {
        items,
        checked_at: chrono::Utc::now(),
    })
}

/// Per-block verdicts for a position nobody holds yet (the wizard's CEO).
#[tauri::command]
pub async fn staffing_check_draft_chain(
    state: State<'_, AppState>,
    position: Position,
    chain: Chain,
) -> ApiResult<EligibilityReport> {
    Ok(state
        .signed_in()
        .await?
        .staffing_draft_report(position, &chain)
        .await?)
}

#[tauri::command]
pub async fn staffing_propose_draft_chain(
    state: State<'_, AppState>,
    position: Position,
    boss: BossChoice,
) -> ApiResult<ChainProposal> {
    Ok(state
        .signed_in()
        .await?
        .staffing_draft_proposal(position, &boss)
        .await?)
}

/// The "New company" wizard's Create.
#[tauri::command]
pub async fn company_create_with_boss(
    state: State<'_, AppState>,
    request: CreateCompanyRequest,
) -> ApiResult<CreatedCompany> {
    let actor = state.owner.current().await?.actor();
    let created = state
        .core
        .create_company_with_boss(&actor, &request)
        .await?;
    state.core.bus.publish(Event::new(
        EventKind::StaffingChanged,
        format!("{} was created with its boss", created.name),
        json!({ "change": "staffing.company_with_boss", "company_id": created.company_id }),
    ));
    Ok(created)
}
