//! Model discovery, manual models, overrides and the connection test.

use super::*;
use crate::catalog::{Discovery, KeyTest};

/// Options for [`Gateway::test_connection`].
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConnectionTestOptions {
    /// The owner agreed to a billed 1-token chat request, for providers whose
    /// key can only be tested that way ([`KeyTest::MinimalChat`]).
    #[serde(default)]
    pub allow_paid_chat: bool,
    /// Model for the chat test; defaults to the account's default model,
    /// then its first known model.
    #[serde(default)]
    pub model: Option<String>,
}

/// What a connection test did.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionTestReport {
    pub account_id: AccountId,
    pub method: KeyTest,
    /// Text for the UI, saying whether the test is billed.
    pub label: &'static str,
    /// A billed request was sent.
    pub billed: bool,
    pub latency_ms: u64,
}

/// Refusal when a billed chat test was not confirmed. Shown to the user as is.
pub const PAID_TEST_NEEDS_CONSENT: &str = "This provider's key can only be tested by sending a 1-token chat request, which the provider bills. Confirm to run it.";

impl Gateway {
    // ---- models ---------------------------------------------------------

    /// Ask the account which models it offers and sync the registry.
    ///
    /// This is not the connection test ([`Gateway::test_connection`] is):
    /// some providers list models without checking the key, so a successful
    /// listing only marks the account healthy where the list needs the key.
    pub async fn discover_models(&self, id: AccountId) -> Result<DiscoveryReport, GatewayError> {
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
                self.inner.models.sync(id, &models).await?;
                if d.key_test == KeyTest::ModelsList {
                    self.note_success(&a).await?;
                }
                self.inner.bus.publish(Event::new(
                    EventKind::ModelsDiscovered,
                    format!(
                        "Discovered {} models on \"{}\"",
                        models.len(),
                        a.display_name
                    ),
                    json!({"account_id": id, "count": models.len()}),
                ));
                Ok(DiscoveryReport {
                    account_id: id,
                    models_found: models.len(),
                })
            }
            Err(e) => {
                self.note_failure(&a, &e).await?;
                Err(e.into())
            }
        }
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
        Ok(self.inner.models.list(account).await?)
    }

    /// Prove the account's key works, by the method its provider allows
    /// (see [`KeyTest`]). Updates health either way. Separate from discovery
    /// (GW-2, GW-13, GW-27, GW-40).
    pub async fn test_connection(
        &self,
        id: AccountId,
        opts: ConnectionTestOptions,
    ) -> Result<ConnectionTestReport, GatewayError> {
        let a = self.account(id).await?;
        let method = a.provider.descriptor().key_test;
        let started = Instant::now();
        let report = |billed| ConnectionTestReport {
            account_id: id,
            method,
            label: method.label(),
            billed,
            latency_ms: started.elapsed().as_millis() as u64,
        };
        let provider = self.provider(&a)?;
        let outcome = match method {
            KeyTest::NotAvailable => {
                return Err(GatewayError::Invalid(method.label().into()));
            }
            KeyTest::MinimalChat => {
                if !opts.allow_paid_chat {
                    return Err(GatewayError::Invalid(PAID_TEST_NEEDS_CONSENT.into()));
                }
                let model = self.test_model(&a, opts.model).await?;
                let req = ChatRequest {
                    model,
                    messages: vec![Message::user("Reply with OK.")],
                    max_tokens: Some(1),
                    ..Default::default()
                };
                // `chat` records the billed usage and updates health itself.
                self.chat(id, &req, &CallContext::default()).await?;
                return Ok(report(true));
            }
            KeyTest::ModelsList => provider.list_models().await.map(|_| ()),
            KeyTest::Get { endpoint } => {
                let url = super::build::resolve_endpoint(&a, endpoint)?;
                provider.authenticated_get(&url).await.map(|_| ())
            }
        };
        match outcome {
            Ok(()) => {
                self.note_success(&a).await?;
                Ok(report(false))
            }
            Err(e) => {
                self.note_failure(&a, &e).await?;
                Err(e.into())
            }
        }
    }

    async fn test_model(
        &self,
        a: &ProviderAccount,
        requested: Option<String>,
    ) -> Result<String, GatewayError> {
        if let Some(m) = requested
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
        {
            return Ok(m);
        }
        if let Some(m) = &a.default_model {
            return Ok(m.clone());
        }
        self.inner
            .models
            .list(Some(a.id))
            .await?
            .into_iter()
            .find(|m| m.available && !m.overrides.disabled)
            .map(|m| m.info.model_id)
            .ok_or_else(|| {
                GatewayError::Invalid(
                    "add a model to this account first: the test sends one chat request to it"
                        .into(),
                )
            })
    }
}
