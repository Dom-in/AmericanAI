//! The connection test, and an honest account of whether it is billed.

use super::*;
use crate::catalog::{KeyTest, ProviderDescriptor};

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

/// Whether the provider bills the test request.
///
/// Never "free" by assumption: a cloud call that generates no tokens (a
/// model list, an account-info read) is [`TestBilling::Unknown`], because
/// providers do not document those calls as free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestBilling {
    /// A chat request: the provider bills its tokens.
    Billed,
    /// The provider runs on the user's machine; no provider bills it.
    NotBilled,
    /// The provider does not document whether this call is billed.
    Unknown,
}

/// What the test for this provider will do and whether it is billed, for
/// the UI to show before the owner clicks Test.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionTestPlan {
    pub method: KeyTest,
    /// Text for the UI, saying what the test sends.
    pub label: &'static str,
    pub billing: TestBilling,
    /// Why `billing` has its value.
    pub billing_note: &'static str,
    /// The test sends a tiny (1-token) chat request.
    pub sends_chat_request: bool,
}

impl ConnectionTestPlan {
    pub fn for_provider(d: &ProviderDescriptor) -> Self {
        let method = d.key_test;
        let sends_chat_request = method == KeyTest::MinimalChat;
        let (billing, billing_note) = if d.local {
            (
                TestBilling::NotBilled,
                "Runs on your own machine; no provider bills it.",
            )
        } else if sends_chat_request {
            (
                TestBilling::Billed,
                "Sends a tiny chat request (1 output token); the provider bills its tokens.",
            )
        } else {
            (
                TestBilling::Unknown,
                "Generates no tokens, but the provider does not document whether this call is billed.",
            )
        };
        Self {
            method,
            label: method.label(),
            billing,
            billing_note,
            sends_chat_request,
        }
    }
}

/// What a connection test did.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionTestReport {
    pub account_id: AccountId,
    pub method: KeyTest,
    /// Text for the UI, saying what the test sent.
    pub label: &'static str,
    pub billing: TestBilling,
    pub billing_note: &'static str,
    /// A tiny chat request was sent (and recorded as usage).
    pub sent_chat_request: bool,
    pub latency_ms: u64,
}

/// Refusal when a billed chat test was not confirmed. Shown to the user as is.
pub const PAID_TEST_NEEDS_CONSENT: &str = "This provider's key can only be tested by sending a 1-token chat request, which the provider bills. Confirm to run it.";

impl Gateway {
    /// What [`Gateway::test_connection`] would send for this account and
    /// whether it is billed. Sends nothing.
    pub async fn connection_test_plan(
        &self,
        id: AccountId,
    ) -> Result<ConnectionTestPlan, GatewayError> {
        let a = self.account(id).await?;
        Ok(ConnectionTestPlan::for_provider(&a.provider.descriptor()))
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
        let plan = ConnectionTestPlan::for_provider(&a.provider.descriptor());
        let method = plan.method;
        let started = Instant::now();
        let report = || ConnectionTestReport {
            account_id: id,
            method,
            label: plan.label,
            billing: plan.billing,
            billing_note: plan.billing_note,
            sent_chat_request: plan.sends_chat_request,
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
                return Ok(report());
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
                Ok(report())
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
