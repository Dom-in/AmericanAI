//! Model listing, discovery, manual models and overrides.

use super::*;
use crate::catalog::{Discovery, KeyTest};

impl Gateway {
    // ---- models ---------------------------------------------------------

    /// The models the account's provider reports right now, as it reports
    /// them. Read-only: the registry is not changed (see
    /// [`Gateway::discover_models`] for that).
    ///
    /// Nothing is added that the provider did not list. Capabilities the
    /// provider does not state are [`Support::Unknown`]; a price it does not
    /// state (or states in an unknown unit or currency) is `pricing: None`.
    /// Local providers report a zero price with [`InfoSource::Local`].
    ///
    /// Errors keep their [`ProviderError`] class (`Auth`, `RateLimited`,
    /// `Unavailable`, ...; see [`ProviderError::class`]) inside
    /// [`GatewayError::Provider`]. A kind with no usable list returns
    /// `ProviderError::Unsupported`. A failure is recorded in the account's
    /// health; a success marks it healthy only where the list needs the key.
    pub async fn list_models(&self, id: AccountId) -> Result<Vec<ModelInfo>, GatewayError> {
        let a = self.account(id).await?;
        let d = a.provider.descriptor();
        if d.discovery == Discovery::Manual {
            return Err(ProviderError::Unsupported(format!(
                "{} has no usable model list: add model ids by hand",
                d.name
            ))
            .into());
        }
        let provider = self.provider(&a)?;
        match provider.list_models().await {
            Ok(models) => {
                if d.key_test == KeyTest::ModelsList {
                    self.note_success(&a).await?;
                }
                Ok(models)
            }
            Err(e) => {
                self.note_failure(&a, &e).await?;
                Err(e.into())
            }
        }
    }

    /// Ask the account which models it offers and sync the registry.
    ///
    /// This is not the connection test ([`Gateway::test_connection`] is):
    /// some providers list models without checking the key, so a successful
    /// listing only marks the account healthy where the list needs the key.
    pub async fn discover_models(&self, id: AccountId) -> Result<DiscoveryReport, GatewayError> {
        Ok(self.discover_models_listed(id).await?.0)
    }

    /// [`Gateway::discover_models`], also returning the listing it synced, so
    /// the layer above can feed the very same listing to the model catalogue
    /// (`aai-models`) without asking the provider twice.
    pub async fn discover_models_listed(
        &self,
        id: AccountId,
    ) -> Result<(DiscoveryReport, Vec<ModelInfo>), GatewayError> {
        let models = self.list_models(id).await?;
        let a = self.account(id).await?;
        self.inner.models.sync(id, &models).await?;
        self.inner.bus.publish(Event::new(
            EventKind::ModelsDiscovered,
            format!(
                "Discovered {} models on \"{}\"",
                models.len(),
                a.display_name
            ),
            json!({"account_id": id, "count": models.len()}),
        ));
        let report = DiscoveryReport {
            account_id: id,
            models_found: models.len(),
        };
        Ok((report, models))
    }

    pub async fn add_manual_model(
        &self,
        id: AccountId,
        model_id: &str,
    ) -> Result<(), GatewayError> {
        let a = self.account(id).await?;
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(GatewayError::Invalid("model id is required".into()));
        }
        let mut info = ModelInfo::basic(model_id);
        if a.provider.descriptor().local {
            info.pricing = Some(Pricing {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                source: InfoSource::Local,
            });
        }
        Ok(self.inner.models.add_manual(id, &info).await?)
    }

    pub async fn set_model_overrides(
        &self,
        id: AccountId,
        model_id: &str,
        o: &ModelOverrides,
    ) -> Result<(), GatewayError> {
        if !self.inner.models.set_overrides(id, model_id, o).await? {
            return Err(GatewayError::Invalid(format!(
                "model {model_id} is not registered for this account"
            )));
        }
        Ok(())
    }

    pub async fn models(
        &self,
        account: Option<AccountId>,
    ) -> Result<Vec<RegisteredModel>, GatewayError> {
        self.sized(self.inner.models.list(account).await?).await
    }
}
