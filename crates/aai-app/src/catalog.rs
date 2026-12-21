//! Feeding provider listings into the model catalogue (aai-models WIRING.md §1).
//!
//! One listing feeds both the gateway registry and the catalogue. A failed
//! listing is recorded as a failure: the catalogue is never given an empty
//! list in its place, so the models it already knows stay as they were.

use crate::AppCore;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_gateway::{Discovery, DiscoveryReport, GatewayError, ProviderAccount};
use aai_models::{CatalogError, ManualModel, Scope, SyncOutcome, SyncReport};
use serde::Serialize;
use serde_json::json;

/// The listing of one account, as applied to the catalogue.
#[derive(Debug, Clone, Serialize)]
pub struct ScopeOutcome {
    pub scope: Scope,
    pub outcome: SyncOutcome,
}

/// What [`AppCore::refresh_catalog`] did, one entry per account it listed.
#[derive(Debug, Clone, Serialize)]
pub struct RefreshResult {
    pub outcomes: Vec<ScopeOutcome>,
}

pub(crate) fn catalog_err(e: CatalogError) -> CoreError {
    match e {
        CatalogError::Invalid(m) => CoreError::Invalid(m),
        CatalogError::NotFound { model_id } => CoreError::NotFound {
            entity: "catalog model",
            id: model_id,
        },
        other => CoreError::Storage(other.to_string()),
    }
}

/// Accounts whose provider can list its models at all.
fn listable(a: &ProviderAccount) -> bool {
    a.provider.descriptor().discovery != Discovery::Manual
}

impl AppCore {
    /// Ask one account for its models, sync the gateway registry and the
    /// catalogue from that same listing, and announce newly seen models.
    /// A failed listing is recorded in the catalogue and returned as the error.
    pub async fn discover_and_catalog(
        &self,
        id: AccountId,
    ) -> CoreResult<(DiscoveryReport, SyncReport)> {
        let account = self.gateway.account(id).await?;
        let scope = Scope::account(id, account.provider);
        match self.gateway.discover_models_listed(id).await {
            Ok((report, models)) => {
                let sync = self.apply_catalog_listing(scope, &models).await?;
                Ok((report, sync))
            }
            Err(e) => {
                self.record_catalog_failure(scope, &e).await?;
                Err(e.into())
            }
        }
    }

    /// List every enabled account that has a model list again and sync the
    /// catalogue. One account failing does not stop the others; its failure
    /// is in the result and in the catalogue's listing status.
    pub async fn refresh_catalog(&self) -> CoreResult<RefreshResult> {
        let mut outcomes = Vec::new();
        for a in self.gateway.accounts().await? {
            if !a.enabled || !listable(&a) {
                continue;
            }
            let scope = Scope::account(a.id, a.provider);
            let outcome = match self.gateway.discover_models_listed(a.id).await {
                Ok((_, models)) => {
                    SyncOutcome::Applied(self.apply_catalog_listing(scope, &models).await?)
                }
                Err(e) => SyncOutcome::ListingFailed {
                    error: self.record_catalog_failure(scope, &e).await?,
                },
            };
            outcomes.push(ScopeOutcome { scope, outcome });
        }
        Ok(RefreshResult { outcomes })
    }

    /// Register a model id the provider does not list, in the gateway
    /// registry and in the catalogue (as a manual entry, which discovery
    /// never marks unavailable).
    pub async fn add_manual_model(&self, id: AccountId, model_id: &str) -> CoreResult<()> {
        self.gateway.add_manual_model(id, model_id).await?;
        let account = self.gateway.account(id).await?;
        let model = ManualModel {
            model_id: model_id.trim().to_string(),
            display_name: None,
            context_window: None,
            max_output_tokens: None,
            capabilities: Vec::new(),
        };
        match self
            .catalog
            .add_manual(Scope::account(id, account.provider), &model)
            .await
        {
            // Already in the catalogue (listed or added before): nothing to add.
            Ok(_) | Err(CatalogError::Duplicate { .. }) => Ok(()),
            Err(e) => Err(catalog_err(e)),
        }
    }

    async fn apply_catalog_listing(
        &self,
        scope: Scope,
        models: &[aai_gateway::ModelInfo],
    ) -> CoreResult<SyncReport> {
        let sync = self
            .catalog
            .apply_listing(scope, models)
            .await
            .map_err(catalog_err)?;
        if !sync.added.is_empty() {
            self.bus.publish(Event::new(
                EventKind::CatalogModelsAdded,
                format!("{} new models in the catalogue", sync.added.len()),
                json!({ "models": sync.added, "scope": scope, "source": "discovery" }),
            ));
        }
        Ok(sync)
    }

    /// Record a failed listing; returns the message that was stored.
    async fn record_catalog_failure(&self, scope: Scope, e: &GatewayError) -> CoreResult<String> {
        let error = e.to_string();
        self.catalog
            .record_listing_failure(scope, &error)
            .await
            .map_err(catalog_err)?;
        Ok(error)
    }
}
