//! Models of paired devices as candidates for employee runs.
//!
//! A device paired over the Bridge (for example a second PC running Ollama)
//! advertises its local models. [`BridgeModels`] wraps the owner's own
//! [`ModelClient`] (normally [`crate::RoutedModels`]) and adds those models as
//! candidates:
//!
//! * **Labelled with the device.** A device model's [`ModelRef`] carries a
//!   device account id ([`device_account_id`]): a version-8 UUID derived from
//!   the device id, never a row of the gateway's account table, and a
//!   provider label `Paired device "<name>"`. It is never mistaken for one of
//!   the owner's cloud accounts: requests for it go to the device, never to
//!   the gateway, and requests for real accounts never go to a device.
//! * **Listed only while usable.** A device's models are candidates only
//!   while it is paired and active (not revoked), grants this installation
//!   `serve_inference`, and is connected; and never while the emergency stop
//!   is engaged.
//! * **Failing over cleanly.** A device that disconnects, is revoked, refuses
//!   or stops mid-request yields a [`ModelFailure`] the runtime treats like
//!   an exhausted account: it writes a handover and switches to the next
//!   candidate. Errors the device's own provider reported keep their
//!   [`FailureClass`].
//!
//! Where device models rank is the owner's choice, through the employee's
//! model policy (`ModelNeeds::policy`):
//!
//! * `"remote_models"`: `"fallback"` (the default: used when none of the
//!   owner's own accounts can serve), `"prefer"` (before the owner's
//!   accounts) or `"never"`;
//! * the policy's `fallback_order` may name a device model by its device
//!   account id; it then ranks by its position like any listed account, and
//!   `only_listed` excludes unlisted device models as it does other models.
//!
//! The serving side is [`crate::GatewayInferenceBackend`] on the device.

use crate::models::{AgentModelPolicy, FallbackEntry, default_fallback_order};
use aai_bridge::hub::BridgeHub;
use aai_bridge::peers::PeerStatus;
use aai_bridge::{BridgeError, InferenceEvent};
use aai_core::id::{AccountId, DeviceId};
use aai_gateway::{
    CallContext, Capabilities, ChatRequest, ChatResponse, InfoSource, ModelInfo, PairedDevices,
    Pricing, ProviderError, ProviderResult, Support,
};
use aai_runtime::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use uuid::Uuid;

/// `kind` of the inference payloads exchanged with a device.
pub const REMOTE_CHAT_KIND: &str = "aai.chat.v1";
/// Prefix of an error a device's provider reported, followed by
/// [`RemoteModelError`] as JSON.
pub const MODEL_ERROR_PREFIX: &str = "aai-model-error:";
/// Key of the model policy field that ranks device models.
pub const REMOTE_MODELS_POLICY_KEY: &str = "remote_models";

/// XORed into the device id so a device account id never equals a device id.
const DEVICE_ACCOUNT_MASK: [u8; 16] = *b"aai-bridge-model";
const MAX_MODEL_ID_CHARS: usize = 200;

/// The account id under which a device's models appear in [`ModelRef`]s and
/// in a policy's `fallback_order`. Deterministic, so a run that was using a
/// device model continues with it after a restart. A version-8 UUID: real
/// accounts get version-7 ids, so the two never collide.
pub fn device_account_id(device: DeviceId) -> AccountId {
    let mut bytes = *device.as_uuid().as_bytes();
    for (b, m) in bytes.iter_mut().zip(DEVICE_ACCOUNT_MASK) {
        *b ^= m;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    AccountId(Uuid::from_bytes(bytes))
}

/// Whether an account id is a device account id (see [`device_account_id`]).
pub fn is_device_account(account: AccountId) -> bool {
    account.as_uuid().get_version_num() == 8
}

/// Where device models rank against the owner's own accounts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteModelUse {
    /// Never use a device's models for this employee.
    Never,
    /// Use them when none of the owner's accounts can serve.
    #[default]
    Fallback,
    /// Try them before the owner's accounts.
    Prefer,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RemotePolicyField {
    remote_models: RemoteModelUse,
}

/// One model a paired device serves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteModel {
    pub device_id: DeviceId,
    pub device_name: String,
    /// See [`device_account_id`].
    pub account_id: AccountId,
    pub model_id: String,
    pub context_window: Option<u32>,
    /// Whether the device says the model can call tools. Unknown is false.
    pub tools: bool,
    /// Whether the device says the model accepts images. Unknown is false.
    pub vision: bool,
}

impl RemoteModel {
    /// The provider label people see, e.g. `Paired device "gpu-box"`.
    pub fn provider_label(&self) -> String {
        format!("Paired device \"{}\"", self.device_name)
    }

    pub fn model_ref(&self) -> ModelRef {
        ModelRef {
            account_id: self.account_id,
            model_id: self.model_id.clone(),
            provider: self.provider_label(),
            context_window: self.context_window,
        }
    }

    fn model_info(&self) -> ModelInfo {
        // A device says yes or nothing, so the rest is not a no.
        let known = |yes: bool| if yes { Support::Yes } else { Support::Unknown };
        ModelInfo {
            context_window: self.context_window,
            capabilities: Capabilities {
                tools: known(self.tools),
                vision: known(self.vision),
                ..Capabilities::default()
            },
            // The owner's own hardware: no provider bills it.
            pricing: Some(Pricing {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                source: InfoSource::Local,
            }),
            ..ModelInfo::basic(&self.model_id)
        }
    }

    fn serves(&self, needs: &ModelNeeds) -> bool {
        (!needs.tools || self.tools) && (!needs.vision || self.vision)
    }
}

/// An error the device's provider reported, carried in an inference error
/// after [`MODEL_ERROR_PREFIX`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteModelError {
    /// `transient`, `account_unavailable`, `model_incompatible` or `fatal`.
    pub class: String,
    /// The provider error kind, e.g. `rate_limited`.
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
}

impl RemoteModelError {
    pub fn encode(&self) -> String {
        format!(
            "{MODEL_ERROR_PREFIX}{}",
            serde_json::to_string(self).unwrap_or_default()
        )
    }

    fn decode(text: &str) -> Option<Self> {
        serde_json::from_str(text.strip_prefix(MODEL_ERROR_PREFIX)?).ok()
    }
}

/// Read a model descriptor a device advertised: a string id, or an object
/// with `id` and optionally `context_window` (or `context`), `tools`, `vision`.
fn parse_descriptor(value: &Value) -> Option<(String, Option<u32>, bool, bool)> {
    let (id, ctx, tools, vision) = match value {
        Value::String(id) => (id.as_str(), None, false, false),
        Value::Object(o) => (
            o.get("id")?.as_str()?,
            o.get("context_window")
                .or_else(|| o.get("context"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
            o.get("tools").and_then(Value::as_bool).unwrap_or(false),
            o.get("vision").and_then(Value::as_bool).unwrap_or(false),
        ),
        _ => return None,
    };
    let valid = !id.trim().is_empty()
        && id.chars().count() <= MAX_MODEL_ID_CHARS
        && !id.chars().any(char::is_control);
    valid.then(|| (id.to_string(), ctx, tools, vision))
}

fn failure(kind: FailureKind, code: &str, message: impl Into<String>) -> ModelFailure {
    ModelFailure::new(kind, code, message)
}

fn position(order: &[FallbackEntry], account: AccountId, model: &str) -> Option<usize> {
    order
        .iter()
        .position(|e| e.account_id == account && e.model_id.as_deref().is_none_or(|m| m == model))
}

/// The models of paired devices, by device account id. This is what the
/// gateway's paired-device accounts use ([`PairedDevices`]).
#[derive(Clone)]
pub struct DeviceModels {
    hub: BridgeHub,
    emergency_stop: Option<Arc<AtomicBool>>,
    call_timeout: Duration,
}

/// The owner's model client plus the models of paired devices. See the
/// module documentation.
#[derive(Clone)]
pub struct BridgeModels {
    inner: Arc<dyn ModelClient>,
    devices: DeviceModels,
    db: aai_storage::Db,
}

impl BridgeModels {
    /// `inner` serves the owner's own accounts (normally [`crate::RoutedModels`]).
    pub fn new(inner: Arc<dyn ModelClient>, hub: BridgeHub, db: &aai_storage::Db) -> Self {
        Self {
            inner,
            devices: DeviceModels::new(hub),
            db: db.clone(),
        }
    }

    /// See [`DeviceModels::with_emergency_stop`].
    pub fn with_emergency_stop(mut self, flag: Arc<AtomicBool>) -> Self {
        self.devices = self.devices.with_emergency_stop(flag);
        self
    }

    /// See [`DeviceModels::with_call_timeout`].
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.devices = self.devices.with_call_timeout(timeout);
        self
    }

    /// See [`DeviceModels::remote_models`].
    pub async fn remote_models(&self) -> Result<Vec<RemoteModel>, BridgeError> {
        self.devices.remote_models().await
    }

    async fn order(&self, policy: &AgentModelPolicy) -> Result<Vec<FallbackEntry>, ModelFailure> {
        if policy.fallback_order.is_empty() {
            default_fallback_order(&self.db).await
        } else {
            Ok(policy.fallback_order.clone())
        }
    }

    /// Device models eligible for this run, best first, with their position
    /// in the owner's fallback order.
    async fn candidates(
        &self,
        needs: &ModelNeeds,
        exclude: &[ModelRef],
        policy: &AgentModelPolicy,
        order: &[FallbackEntry],
    ) -> Vec<(Option<usize>, RemoteModel)> {
        let models = match self.remote_models().await {
            Ok(models) => models,
            Err(e) => {
                tracing::warn!(error = %e, "could not list the models of paired devices");
                return Vec::new();
            }
        };
        let mut out: Vec<(Option<usize>, RemoteModel)> = models
            .into_iter()
            .filter(|m| m.serves(needs))
            .filter(|m| {
                !exclude
                    .iter()
                    .any(|x| x.account_id == m.account_id && x.model_id == m.model_id)
            })
            .map(|m| (position(order, m.account_id, &m.model_id), m))
            .filter(|(pos, _)| !policy.only_listed || order.is_empty() || pos.is_some())
            .collect();
        // Listed ones by their position, then the rest in listing order.
        out.sort_by_key(|(pos, _)| pos.unwrap_or(usize::MAX));
        out
    }
}

impl DeviceModels {
    pub fn new(hub: BridgeHub) -> Self {
        Self {
            hub,
            emergency_stop: None,
            call_timeout: Duration::from_secs(10 * 60),
        }
    }

    /// The application's emergency-stop flag: while set, no device model is
    /// offered or called (the hub's own halt has the same effect).
    pub fn with_emergency_stop(mut self, flag: Arc<AtomicBool>) -> Self {
        self.emergency_stop = Some(flag);
        self
    }

    /// Longest wait for one device model request (default 10 minutes).
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    fn stopped(&self) -> bool {
        self.hub.is_halted()
            || self
                .emergency_stop
                .as_ref()
                .is_some_and(|f| f.load(Ordering::SeqCst))
    }

    /// Models of paired, active, connected devices that grant this
    /// installation `serve_inference`; empty while stopped. Sorted by device
    /// name, then model id.
    pub async fn remote_models(&self) -> Result<Vec<RemoteModel>, BridgeError> {
        if self.stopped() {
            return Ok(Vec::new());
        }
        let names: HashMap<DeviceId, String> = self
            .hub
            .devices()
            .await?
            .into_iter()
            .map(|p| (p.device_id, p.name))
            .collect();
        let mut out: Vec<RemoteModel> = Vec::new();
        for (device, descriptor) in self.hub.models().await? {
            let Some((model_id, context_window, tools, vision)) = parse_descriptor(&descriptor)
            else {
                continue;
            };
            if out
                .iter()
                .any(|m| m.device_id == device && m.model_id == model_id)
            {
                continue;
            }
            out.push(RemoteModel {
                device_id: device,
                device_name: names.get(&device).cloned().unwrap_or_default(),
                account_id: device_account_id(device),
                model_id,
                context_window,
                tools,
                vision,
            });
        }
        out.sort_by(|a, b| {
            (&a.device_name, a.device_id, &a.model_id).cmp(&(
                &b.device_name,
                b.device_id,
                &b.model_id,
            ))
        });
        Ok(out)
    }

    async fn call_device(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
    ) -> Result<ChatResponse, ModelFailure> {
        if self.stopped() {
            return Err(failure(
                FailureKind::AccountUnavailable,
                "emergency_stop",
                "the emergency stop is engaged; paired devices are not used",
            ));
        }
        let devices = self
            .hub
            .devices()
            .await
            .map_err(|e| failure(FailureKind::AccountUnavailable, "bridge", e.to_string()))?;
        let Some(device) = devices
            .into_iter()
            .find(|d| device_account_id(d.device_id) == model.account_id)
        else {
            return Err(failure(
                FailureKind::AccountUnavailable,
                "device_unpaired",
                "the paired device serving this model is no longer paired",
            ));
        };
        let name = &device.name;
        if device.status != PeerStatus::Active {
            return Err(failure(
                FailureKind::AccountUnavailable,
                "device_revoked",
                format!("paired device \"{name}\" has been revoked"),
            ));
        }
        let advertised = self
            .remote_models()
            .await
            .unwrap_or_default()
            .into_iter()
            .any(|m| m.device_id == device.device_id && m.model_id == model.model_id);
        if !advertised {
            let (kind, code, why) = if self.hub.is_online(device.device_id) {
                (
                    FailureKind::ModelIncompatible,
                    "model_not_advertised",
                    format!(
                        "paired device \"{name}\" does not offer {} (any more)",
                        model.model_id
                    ),
                )
            } else {
                (
                    FailureKind::AccountUnavailable,
                    "device_offline",
                    format!("paired device \"{name}\" is not connected"),
                )
            };
            return Err(failure(kind, code, why));
        }

        let mut req = req.clone();
        req.model = model.model_id.clone();
        // Only the conversation goes to the device: no account, employee or task ids.
        let payload = json!({ "kind": REMOTE_CHAT_KIND, "request": req });
        let mut stream = self
            .hub
            .infer(device.device_id, &model.model_id, payload)
            .await
            .map_err(|e| bridge_failure(&e, name))?;
        let outcome = tokio::time::timeout(self.call_timeout, async {
            while let Some(event) = stream.next().await {
                match event {
                    InferenceEvent::Chunk(_) => {}
                    InferenceEvent::Done { response, .. } => return Ok(response),
                    InferenceEvent::Failed(e) => return Err(e),
                }
            }
            Err("disconnected".to_string())
        })
        .await;
        let response = match outcome {
            Err(_) => {
                // Dropping the stream tells the device to stop generating.
                drop(stream);
                return Err(failure(
                    FailureKind::Transient,
                    "device_timeout",
                    format!(
                        "paired device \"{name}\" did not answer within {} s",
                        self.call_timeout.as_secs()
                    ),
                ));
            }
            Ok(Err(e)) => return Err(device_error_failure(&e, name)),
            Ok(Ok(response)) => response,
        };
        response
            .as_ref()
            .and_then(|r| r.get("response"))
            .and_then(|r| serde_json::from_value::<ChatResponse>(r.clone()).ok())
            .ok_or_else(|| {
                failure(
                    FailureKind::AccountUnavailable,
                    "device_bad_response",
                    format!("paired device \"{name}\" sent an answer that is not a chat response"),
                )
            })
    }
}

fn bridge_failure(e: &BridgeError, name: &str) -> ModelFailure {
    match e {
        BridgeError::Halted => failure(
            FailureKind::AccountUnavailable,
            "emergency_stop",
            "the emergency stop is engaged; paired devices are not used",
        ),
        BridgeError::Revoked | BridgeError::UnknownDevice | BridgeError::NotFound { .. } => {
            failure(
                FailureKind::AccountUnavailable,
                "device_unpaired",
                format!("paired device \"{name}\" is no longer paired"),
            )
        }
        BridgeError::NotGranted(_) | BridgeError::Refused(_) => failure(
            FailureKind::AccountUnavailable,
            "device_refused",
            format!("paired device \"{name}\" does not serve models to this installation"),
        ),
        BridgeError::FrameTooLarge { .. } => failure(
            FailureKind::ModelIncompatible,
            "context_too_long",
            format!("the conversation is too large to send to paired device \"{name}\""),
        ),
        BridgeError::Offline(_) | BridgeError::Closed => failure(
            FailureKind::AccountUnavailable,
            "device_offline",
            format!("paired device \"{name}\" is not connected"),
        ),
        other => failure(
            FailureKind::AccountUnavailable,
            "device_unreachable",
            format!("paired device \"{name}\" could not be reached: {other}"),
        ),
    }
}

/// Map the error text that ended a device inference request.
fn device_error_failure(error: &str, name: &str) -> ModelFailure {
    if let Some(e) = RemoteModelError::decode(error) {
        let kind = match e.class.as_str() {
            "transient" => FailureKind::Transient,
            "model_incompatible" => FailureKind::ModelIncompatible,
            "fatal" => FailureKind::Fatal,
            _ => FailureKind::AccountUnavailable,
        };
        let message: String = e.message.chars().take(500).collect();
        return ModelFailure::new(kind, e.kind, format!("paired device \"{name}\": {message}"))
            .with_retry_after(e.retry_after_ms.map(Duration::from_millis));
    }
    let detail: String = error.chars().take(300).collect();
    let (kind, code) = if error == "disconnected" {
        (FailureKind::AccountUnavailable, "device_disconnected")
    } else if error.starts_with("stopped:") {
        (FailureKind::AccountUnavailable, "emergency_stop")
    } else if error.starts_with("refused:") {
        (FailureKind::AccountUnavailable, "device_refused")
    } else if error.starts_with("busy:") {
        (FailureKind::Transient, "device_busy")
    } else {
        (FailureKind::AccountUnavailable, "device_error")
    };
    failure(kind, code, format!("paired device \"{name}\": {detail}"))
}

#[async_trait]
impl ModelClient for BridgeModels {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        let use_remote = serde_json::from_value::<RemotePolicyField>(needs.policy.clone())
            .map(|p| p.remote_models)
            .unwrap_or_default();
        if use_remote == RemoteModelUse::Never || self.devices.stopped() {
            return self.inner.select(needs, estimated_tokens, exclude).await;
        }
        // An invalid policy is reported by the inner client with its own wording.
        let policy: AgentModelPolicy = if needs.policy.is_null() {
            AgentModelPolicy::default()
        } else {
            match serde_json::from_value(needs.policy.clone()) {
                Ok(p) => p,
                Err(_) => return self.inner.select(needs, estimated_tokens, exclude).await,
            }
        };
        let order = self.order(&policy).await?;
        let remote = self.candidates(needs, exclude, &policy, &order).await;
        if use_remote == RemoteModelUse::Prefer
            && let Some((_, best)) = remote.first()
        {
            return Ok(best.model_ref());
        }
        match self.inner.select(needs, estimated_tokens, exclude).await {
            Ok(own) => {
                // A device model the owner listed ahead of this one wins.
                let own_pos = position(&order, own.account_id, &own.model_id).unwrap_or(usize::MAX);
                match remote.first() {
                    Some((Some(pos), best)) if *pos < own_pos => Ok(best.model_ref()),
                    _ => Ok(own),
                }
            }
            Err(f) if f.kind == FailureKind::NoRoute => match remote.first() {
                Some((_, best)) => Ok(best.model_ref()),
                None => Err(f),
            },
            Err(f) => Err(f),
        }
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        if is_device_account(model.account_id) {
            self.devices.call_device(model, req).await
        } else {
            self.inner.call(model, req, ctx).await
        }
    }
}

#[async_trait]
impl PairedDevices for DeviceModels {
    async fn list_models(&self, account: AccountId) -> ProviderResult<Vec<ModelInfo>> {
        let models = self
            .remote_models()
            .await
            .map_err(ProviderError::device_offline)?;
        let models: Vec<ModelInfo> = models
            .into_iter()
            .filter(|m| m.account_id == account)
            .map(|m| m.model_info())
            .collect();
        // Nothing listed may also mean that it cannot be asked; the caller
        // must not take that for a device without models.
        if models.is_empty() {
            let devices = self.hub.devices().await.unwrap_or_default();
            let device = devices
                .iter()
                .find(|d| device_account_id(d.device_id) == account);
            match device {
                Some(d) if self.hub.is_online(d.device_id) && !self.stopped() => {}
                Some(d) => {
                    return Err(ProviderError::device_offline(format!(
                        "\"{}\" is not connected",
                        d.name
                    )));
                }
                None => return Err(ProviderError::device_offline("it is no longer paired")),
            }
        }
        Ok(models)
    }

    async fn chat(&self, account: AccountId, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let model = ModelRef {
            account_id: account,
            model_id: req.model.clone(),
            provider: String::new(),
            context_window: None,
        };
        self.call_device(&model, req).await.map_err(provider_error)
    }
}

/// A device failure as the gateway's own error, with the same consequence.
fn provider_error(f: ModelFailure) -> ProviderError {
    match (f.kind, f.code.as_str()) {
        (_, "context_too_long") => ProviderError::ContextTooLong(f.message),
        (_, "device_timeout") => ProviderError::Timeout,
        (FailureKind::Transient, _) => match f.retry_after {
            Some(d) => ProviderError::RateLimited {
                retry_after: Some(d),
            },
            None => ProviderError::Server {
                status: 503,
                message: f.message,
            },
        },
        (FailureKind::ModelIncompatible, _) => ProviderError::ModelNotFound(f.message),
        (FailureKind::Fatal, _) => ProviderError::InvalidRequest(f.message),
        _ => ProviderError::device_offline(f.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_account_ids_are_stable_distinct_and_recognisable() {
        let device = DeviceId::new();
        let a = device_account_id(device);
        assert_eq!(a, device_account_id(device));
        assert_ne!(a.as_uuid(), device.as_uuid());
        assert_ne!(a, device_account_id(DeviceId::new()));
        assert!(is_device_account(a));
        assert!(!is_device_account(AccountId::new()));
    }

    #[test]
    fn descriptors_are_read_leniently_and_unknown_capabilities_count_as_absent() {
        assert_eq!(
            parse_descriptor(&json!("llama3")),
            Some(("llama3".into(), None, false, false))
        );
        assert_eq!(
            parse_descriptor(&json!({"id": "qwen", "context": 8192, "tools": true})),
            Some(("qwen".into(), Some(8192), true, false))
        );
        assert_eq!(parse_descriptor(&json!({"name": "x"})), None);
        assert_eq!(parse_descriptor(&json!("bad\nid")), None);
        assert_eq!(parse_descriptor(&json!(7)), None);
    }

    #[test]
    fn device_errors_keep_their_class() {
        let e = RemoteModelError {
            class: "transient".into(),
            kind: "rate_limited".into(),
            message: "slow down".into(),
            retry_after_ms: Some(1500),
        };
        let f = device_error_failure(&e.encode(), "box");
        assert_eq!(f.kind, FailureKind::Transient);
        assert_eq!(f.code, "rate_limited");
        assert_eq!(f.retry_after, Some(Duration::from_millis(1500)));
        assert_eq!(
            device_error_failure("disconnected", "box").code,
            "device_disconnected"
        );
        assert_eq!(
            device_error_failure("stopped: emergency stop", "box").kind,
            FailureKind::AccountUnavailable
        );
        assert_eq!(
            device_error_failure("model exploded", "box").kind,
            FailureKind::AccountUnavailable
        );
    }
}
