//! The model registry joined with the account each model belongs to.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::staffing::staffing_err;
use aai_core::CoreResult;
use aai_core::id::AccountId;
use aai_gateway::{ModelOverrides, ProviderKind, RegisteredModel};
use aai_security::Actor;
use aai_staffing::{ModelKey, Tier};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
pub struct ModelEntry {
    #[serde(flatten)]
    pub model: RegisteredModel,
    pub account_name: String,
    pub provider: ProviderKind,
    pub provider_name: String,
    /// The provider runs on the user's own hardware.
    pub local: bool,
    pub account_enabled: bool,
}

impl AppCore {
    /// Every registered model (optionally for one account) with its account's
    /// name and provider, ordered by provider, account, then model id.
    pub async fn model_catalog(&self, account: Option<AccountId>) -> CoreResult<Vec<ModelEntry>> {
        let accounts: HashMap<_, _> = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let mut entries: Vec<ModelEntry> = self
            .gateway
            .models(account)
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
                    local: d.local,
                    account_enabled: a.enabled,
                })
            })
            .collect();
        entries.sort_by(|x, y| {
            (
                x.provider_name.as_str(),
                x.account_name.as_str(),
                x.model.info.model_id.as_str(),
            )
                .cmp(&(
                    y.provider_name.as_str(),
                    y.account_name.as_str(),
                    y.model.info.model_id.as_str(),
                ))
        });
        Ok(entries)
    }

    /// Save a person's corrections to a model. Their judgement of its
    /// strength (1 light to 5 frontier) is also its rating for staffing:
    /// without one, a model can never lead a company.
    pub async fn correct_model(
        &self,
        actor: &Actor,
        account: AccountId,
        model_id: &str,
        overrides: &ModelOverrides,
    ) -> CoreResult<()> {
        let before = self
            .gateway
            .models(Some(account))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model_id)
            .and_then(|m| m.overrides.tier);
        self.gateway
            .set_model_overrides(account, model_id, overrides)
            .await?;
        if overrides.tier == before {
            return Ok(());
        }
        let provider = self.gateway.account(account).await?.provider;
        let key = ModelKey::new(crate::staffing::provider_key(provider), model_id);
        let tier = staffing_tier(overrides.tier);
        self.staffing
            .set_tier(actor, &key, tier, "")
            .await
            .map_err(staffing_err)?;
        // The same entry as a rating given under Staffing.
        self.record_change(
            actor,
            ChangeRecord::new("staffing.tier.set", "staffing")
                .details(json!({ "model": key, "tier": tier, "note": "" })),
        )
        .await;
        Ok(())
    }
}

fn staffing_tier(judged: Option<u8>) -> Tier {
    match judged {
        None => Tier::Unrated,
        Some(0..=2) => Tier::Light,
        Some(3) => Tier::Standard,
        Some(4) => Tier::Strong,
        Some(_) => Tier::Frontier,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::NewAccount;

    #[tokio::test]
    async fn catalog_carries_account_and_provider_details() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = core
            .gateway
            .add_account(NewAccount {
                provider: ProviderKind::Mock,
                display_name: "Offline demo".into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: None,
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        assert!(
            core.model_catalog(None).await.unwrap().is_empty(),
            "nothing is listed before discovery"
        );
        core.gateway.discover_models(a.id).await.unwrap();
        let entries = core.model_catalog(Some(a.id)).await.unwrap();
        assert_eq!(
            entries
                .iter()
                .map(|e| e.model.info.model_id.as_str())
                .collect::<Vec<_>>(),
            vec!["mock-fast", "mock-smart"]
        );
        assert!(
            entries
                .iter()
                .all(|e| e.account_name == "Offline demo" && e.local && e.account_enabled)
        );
        // The flattened shape is what front ends consume.
        let json = serde_json::to_value(&entries[0]).unwrap();
        assert_eq!(json["info"]["model_id"], "mock-fast");
        assert_eq!(json["provider"], "mock");
    }
}
