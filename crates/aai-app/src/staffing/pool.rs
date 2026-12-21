//! The owner's connected pool (aai-staffing `ConnectedPool`): every model
//! the gateway lists on an API-key or local account, with its readiness and
//! the owner's staffing tier. Bosses, hires and chains pick from this list
//! only. Subscription sign-ins through a vendor CLI are not listed yet.
//!
//! Prices are never guessed: a model without a listed price is
//! `Price::Unknown`. Capabilities are what the provider reported; the latest
//! local capability probe (FG-08), when there is one, rides along so a model
//! that failed the tool probe never fills a position that needs tools, and so
//! does the one tool check a person can ask for in the hire step.

use super::draft::staffing_err;
use crate::model_probe::{measured, probes_of, tool_checks_of};
use crate::{AppCore, ModelEntry};
use aai_core::CoreResult;
use aai_gateway::{Gateway, HealthStatus};
use aai_models::CatalogStore;
use aai_staffing::{
    Capabilities, ConnectedPool, ConnectionKind, ConnectionStatus, ModelFacts, ModelKey, PoolEntry,
    Price, StaffingService, Support, Tier,
};
use std::collections::HashMap;

fn support(s: aai_gateway::Support) -> Support {
    match s {
        aai_gateway::Support::Yes => Support::Yes,
        aai_gateway::Support::No => Support::No,
        aai_gateway::Support::Unknown => Support::Unknown,
    }
}

impl AppCore {
    /// Every (account, model) the gateway lists, with its readiness and tier.
    pub async fn connected_pool(&self) -> CoreResult<ConnectedPool> {
        pool_of(&self.gateway, &self.staffing, &self.catalog).await
    }
}

/// The provider part of a model's staffing key.
pub(crate) fn provider_key(kind: aai_gateway::ProviderKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// [`AppCore::connected_pool`] from its sources, for tools built before the
/// app is assembled.
pub(crate) async fn pool_of(
    gateway: &Gateway,
    staffing: &StaffingService,
    catalog: &CatalogStore,
) -> CoreResult<ConnectedPool> {
    let probes = probes_of(catalog).await?;
    let checks = tool_checks_of(catalog).await?;
    let accounts: HashMap<_, _> = gateway
        .accounts()
        .await?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let tiers = staffing.tier_book().await.map_err(staffing_err)?;
    let entries = gateway
        .models(None)
        .await?
        .into_iter()
        .filter_map(|model| {
            let a = accounts.get(&model.account_id)?;
            let d = a.provider.descriptor();
            Some(ModelEntry {
                model,
                account_name: a.display_name.clone(),
                provider: a.provider,
                provider_name: d.name.to_string(),
                local: a.on_this_computer(),
                account_enabled: a.enabled,
            })
        })
        .map(|e| {
            let info = &e.model.info;
            let id = (e.model.account_id, info.model_id.clone());
            let provider = provider_key(e.provider);
            let price = match &info.pricing {
                _ if e.local => Price::Local,
                _ if e.provider.is_personal_plan() => Price::Subscription,
                Some(p) if p.is_free() => Price::FreeTier,
                Some(p) => Price::paid(p.input_per_mtok, p.output_per_mtok),
                None => Price::Unknown,
            };
            let status = if !e.account_enabled || e.model.overrides.disabled {
                ConnectionStatus::Disabled
            } else if !e.model.available
                || accounts.get(&e.model.account_id).map(|a| a.health.status)
                    == Some(HealthStatus::Unavailable)
            {
                ConnectionStatus::Unavailable
            } else {
                ConnectionStatus::Ready
            };
            PoolEntry {
                connection_id: e.model.account_id,
                kind: if e.local {
                    ConnectionKind::Local
                } else if e.provider.is_personal_plan() {
                    ConnectionKind::Subscription
                } else {
                    ConnectionKind::ApiKey
                },
                connection_name: e.account_name.clone(),
                provider_name: e.provider_name.clone(),
                facts: ModelFacts {
                    key: ModelKey::new(provider, info.model_id.clone()),
                    display_name: info.display_name.clone(),
                    local: e.local,
                    capabilities: Capabilities {
                        tools: support(info.capabilities.tools),
                        reasoning: support(info.capabilities.reasoning),
                        structured_output: support(info.capabilities.structured_output),
                        vision: support(info.capabilities.vision),
                    },
                    context_window: info.context_window,
                    price,
                    probe: measured(
                        probes.get(&id),
                        checks.get(&id),
                        support(info.capabilities.tools),
                    ),
                },
                status,
                tier: Tier::Unrated,
            }
        })
        .collect();
    Ok(ConnectedPool::new(entries).with_tiers(&tiers))
}
