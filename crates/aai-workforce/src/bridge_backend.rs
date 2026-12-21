//! The device side of remote models: serves this installation's *local*
//! models (Ollama, LM Studio, vLLM...) to the hub it is paired with.
//!
//! Only accounts whose provider is local (`ProviderDescriptor::local`) are
//! ever served. A cloud account on this device is never used on behalf of
//! another installation, so no credential of this device is spent, or
//! exposed, by a peer's request. The owner can narrow the set further to
//! named accounts with [`GatewayInferenceBackend::only_accounts`].
//!
//! Requests arrive as `{"kind": "aai.chat.v1", "request": <ChatRequest>}`
//! and are answered with `{"kind": "aai.chat.v1", "response": <ChatResponse>}`.
//! Nothing is executed here: a tool call in the answer is just part of the
//! answer, carried out (or not) by the requesting installation.

use crate::bridge_models::{REMOTE_CHAT_KIND, RemoteModelError};
use aai_bridge::app::{
    CancelSignal, ChunkSink, InferenceBackend, InferenceOutcome, InferenceRequest,
};
use aai_core::id::AccountId;
use aai_gateway::{
    CallContext, ChatRequest, FailureClass, Gateway, GatewayError, InfoSource, ModelInfo,
    ProviderAccount, Support, probe_allowed,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;

/// Serves the local models of this device's gateway to paired peers.
#[derive(Clone)]
pub struct GatewayInferenceBackend {
    gateway: Gateway,
    only: Option<Vec<AccountId>>,
    this_pc_only: bool,
}

impl GatewayInferenceBackend {
    /// Serve every enabled local-provider account of `gateway`.
    pub fn new(gateway: Gateway) -> Self {
        Self {
            gateway,
            only: None,
            this_pc_only: false,
        }
    }

    /// Serve only these accounts (still only if their provider is local).
    pub fn only_accounts(mut self, accounts: Vec<AccountId>) -> Self {
        self.only = Some(accounts);
        self
    }

    /// Serve only models that run on this very computer: accounts whose server
    /// answers on a loopback address, and of those no model the server itself
    /// passes on to a cloud. A model of another paired device is never passed
    /// on either way.
    pub fn on_this_pc_only(mut self) -> Self {
        self.this_pc_only = true;
        self
    }

    fn servable(&self, account: &ProviderAccount) -> bool {
        account.enabled
            && account.provider.on_this_computer()
            && (!self.this_pc_only || probe_allowed(account).is_ok())
            && self
                .only
                .as_ref()
                .is_none_or(|only| only.contains(&account.id))
    }

    /// Whether this very model of this very account is one that is served.
    pub async fn has(&self, account: AccountId, model: &str) -> Result<bool, GatewayError> {
        if !self.servable(&self.gateway.account(account).await?) {
            return Ok(false);
        }
        let models = self.gateway.models(Some(account)).await?;
        let mut same = models.iter().filter(|m| m.info.model_id == model);
        Ok(same.any(|m| !runs_in_a_cloud(&m.info, self.this_pc_only)))
    }

    /// `(account, model descriptor)` for every model served, first account wins a model id.
    async fn served(&self) -> Result<Vec<(AccountId, String, Value)>, GatewayError> {
        let mut out: Vec<(AccountId, String, Value)> = Vec::new();
        for account in self.gateway.accounts().await? {
            if !self.servable(&account) {
                continue;
            }
            for model in self.gateway.models(Some(account.id)).await? {
                if runs_in_a_cloud(&model.info, self.this_pc_only) {
                    continue;
                }
                if !model.available || out.iter().any(|(_, id, _)| *id == model.info.model_id) {
                    continue;
                }
                let caps = &model.info.capabilities;
                let descriptor = json!({
                    "id": model.info.model_id,
                    "context_window": model.info.context_window,
                    "tools": caps.tools == Support::Yes,
                    "vision": caps.vision == Support::Yes,
                });
                out.push((account.id, model.info.model_id.clone(), descriptor));
            }
        }
        Ok(out)
    }
}

/// Ollama offers models that run on its own servers under a local name,
/// tagged `cloud` (`gpt-oss:120b-cloud`, `glm-4.6:cloud`), and signs in with
/// the owner's account there. The gateway stores no zero price for them.
fn runs_in_a_cloud(model: &ModelInfo, strict: bool) -> bool {
    let tagged = model
        .model_id
        .rsplit_once(':')
        .is_some_and(|(_, tag)| tag == "cloud" || tag.ends_with("-cloud"));
    let local = model
        .pricing
        .as_ref()
        .is_some_and(|p| p.source == InfoSource::Local);
    tagged || (strict && !local)
}

fn class_name(class: FailureClass) -> &'static str {
    match class {
        FailureClass::Transient => "transient",
        FailureClass::AccountUnavailable => "account_unavailable",
        FailureClass::ModelIncompatible => "model_incompatible",
        FailureClass::Fatal => "fatal",
    }
}

fn model_error(class: &str, kind: &str, message: impl Into<String>) -> String {
    RemoteModelError {
        class: class.into(),
        kind: kind.into(),
        message: message.into(),
        retry_after_ms: None,
    }
    .encode()
}

#[async_trait]
impl InferenceBackend for GatewayInferenceBackend {
    async fn models(&self) -> Vec<Value> {
        match self.served().await {
            Ok(models) => models.into_iter().map(|(_, _, d)| d).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "could not list local models for paired devices");
                Vec::new()
            }
        }
    }

    async fn infer(
        &self,
        request: InferenceRequest,
        _chunks: Arc<dyn ChunkSink>,
        mut cancel: CancelSignal,
    ) -> Result<InferenceOutcome, String> {
        if request.payload.get("kind").and_then(Value::as_str) != Some(REMOTE_CHAT_KIND) {
            return Err(model_error(
                "fatal",
                "invalid_request",
                "unsupported request kind",
            ));
        }
        let mut chat: ChatRequest = request
            .payload
            .get("request")
            .cloned()
            .and_then(|r| serde_json::from_value(r).ok())
            .ok_or_else(|| model_error("fatal", "invalid_request", "malformed chat request"))?;
        chat.model = request.model.clone();
        let served = self
            .served()
            .await
            .map_err(|e| model_error("account_unavailable", "gateway", e.to_string()))?;
        let Some((account, _, _)) = served.into_iter().find(|(_, id, _)| *id == chat.model) else {
            return Err(model_error(
                "model_incompatible",
                "model_not_found",
                format!("{} is not served by this device", chat.model),
            ));
        };
        // Usage is recorded on this device too, without the peer's ids.
        let ctx = CallContext {
            employee_id: None,
            task_id: None,
            purpose: Some("bridge_peer".into()),
            ..Default::default()
        };
        let response = tokio::select! {
            r = self.gateway.chat(account, &chat, &ctx) => r,
            _ = cancel.cancelled() => return Err("cancelled".into()),
        };
        match response {
            Ok(resp) => Ok(InferenceOutcome {
                usage: Some(json!({
                    "input_tokens": resp.usage.input_tokens,
                    "output_tokens": resp.usage.output_tokens,
                })),
                response: Some(json!({ "kind": REMOTE_CHAT_KIND, "response": resp })),
            }),
            Err(GatewayError::Provider(e)) => Err(RemoteModelError {
                class: class_name(e.class()).into(),
                kind: e.kind().into(),
                message: e.to_string(),
                retry_after_ms: e
                    .retry_after()
                    .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            }
            .encode()),
            Err(e) => Err(model_error("account_unavailable", "gateway", e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::Pricing;

    #[test]
    fn a_model_that_a_local_server_passes_on_is_not_on_this_computer() {
        let model = |id: &str, source: Option<InfoSource>| ModelInfo {
            pricing: source.map(|source| Pricing {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                source,
            }),
            ..ModelInfo::basic(id)
        };
        let local = || Some(InfoSource::Local);
        for id in ["glm-4.6:cloud", "gpt-oss:120b-cloud"] {
            assert!(runs_in_a_cloud(&model(id, local()), false), "{id}");
            assert!(runs_in_a_cloud(&model(id, local()), true), "{id}");
        }
        for id in ["llama3:8b", "cloud-writer", "cloud:7b"] {
            assert!(!runs_in_a_cloud(&model(id, local()), true), "{id}");
        }
        // Not known to run here: offered only where that is accepted.
        assert!(runs_in_a_cloud(&model("llama3", None), true));
        assert!(!runs_in_a_cloud(&model("llama3", None), false));
    }
}
