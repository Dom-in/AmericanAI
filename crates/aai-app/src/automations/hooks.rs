//! Owner event hooks (FG-14) in the application: the executor for the two
//! hook actions the engine does not know how to do itself, and creating a
//! hook from the Automations screen's "On event" form.
//!
//! `automation.start` goes back into the engine
//! ([`AutomationService::trigger_from_automation`], which carries the loop
//! protection). `webhook.post` sends one JSON POST with this app's HTTP
//! client: https only (or http to this computer), no redirects, a short
//! timeout, and a body of ids and the event summary only. Every other action
//! is the workforce's, unchanged, so a hook can do nothing a starter
//! automation could not. Both new actions pass the engine's risk gate like
//! any other step (`webhook.post` is medium risk).

use crate::AppCore;
use aai_automation::hooks::{
    HookSpec, POST_WEBHOOK, START_AUTOMATION, check_webhook_url, hook_action_specs,
};
use aai_automation::{
    ActionCall, ActionCatalog, ActionExecutor, ActionOutcome, AutomationService, RunContext,
    SecretLookup, TriggerOutcome, Workflow,
};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use aai_workforce::WorkforceActions;
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(10);
/// Headers of a signed webhook: `sha256=<hex>` over `"{timestamp}.{body}"`.
const SIGNATURE_HEADER: &str = "x-americanai-signature";
const TIMESTAMP_HEADER: &str = "x-americanai-timestamp";

/// The workforce catalogue plus the two hook actions.
pub(crate) fn hook_catalog() -> ActionCatalog {
    let catalog = WorkforceActions::catalog();
    for spec in hook_action_specs() {
        catalog.register(spec);
    }
    catalog
}

/// The engine, bound after it is built (it needs this executor first).
#[derive(Clone, Default)]
pub(crate) struct LateEngine(Arc<OnceLock<AutomationService>>);

impl LateEngine {
    pub(crate) fn bind(&self, engine: AutomationService) {
        if self.0.set(engine).is_err() {
            tracing::warn!("automation engine bound twice to the hook executor; the first is kept");
        }
    }
}

/// The application's action executor: hook actions here, the rest to the
/// workforce.
pub(crate) struct HookActions {
    inner: WorkforceActions,
    engine: LateEngine,
    secrets: Arc<dyn SecretLookup>,
    http: Result<reqwest::Client, String>,
}

impl HookActions {
    pub(crate) fn new(
        inner: WorkforceActions,
        engine: LateEngine,
        secrets: Arc<dyn SecretLookup>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(WEBHOOK_TIMEOUT)
            .build()
            .map_err(|e| format!("webhook client: {e}"));
        Self {
            inner,
            engine,
            secrets,
            http,
        }
    }

    async fn start(&self, call: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        let Some(engine) = self.engine.0.get() else {
            return ActionOutcome::failed("the automation engine is still starting", true);
        };
        let Some(target) = call
            .params
            .get("workflow_id")
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
        else {
            return ActionOutcome::failed("automation.start needs a workflow_id", false);
        };
        match engine.get(target).await {
            Ok(wf) if wf.spec.company != ctx.company => {
                return ActionOutcome::failed(
                    "an automation may only start automations of its own company",
                    false,
                );
            }
            Ok(_) => {}
            Err(e) => return ActionOutcome::failed(e.to_string(), false),
        }
        match engine.trigger_from_automation(target, ctx).await {
            Ok(TriggerOutcome::Started(run)) => {
                ActionOutcome::success(json!({ "workflow_run_id": run.id }))
            }
            Ok(TriggerOutcome::Skipped(reason)) => ActionOutcome::failed(
                format!(
                    "the automation was not started: {}",
                    super::skip_text(&reason)
                ),
                false,
            ),
            Err(e) => ActionOutcome::failed(e.to_string(), true),
        }
    }

    async fn post(&self, call: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        let http = match &self.http {
            Ok(c) => c,
            Err(e) => return ActionOutcome::failed(e.clone(), false),
        };
        let Some(url) = call.params.get("url").and_then(Value::as_str) else {
            return ActionOutcome::failed("webhook.post needs a url", false);
        };
        if let Err(e) = check_webhook_url(url) {
            return ActionOutcome::failed(e, false);
        }
        let body = webhook_body(ctx);
        let bytes = match serde_json::to_vec(&body) {
            Ok(b) => b,
            Err(e) => return ActionOutcome::failed(e.to_string(), false),
        };
        let mut req = http
            .post(url.trim())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", &ctx.idempotency_key);
        if let Some(reference) = call.params.get("secret_ref").and_then(Value::as_str) {
            let secret = match self.secrets.lookup(reference).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return ActionOutcome::failed(
                        format!("no signing secret is stored under \"{reference}\""),
                        false,
                    );
                }
                Err(e) => return ActionOutcome::failed(e, false),
            };
            let ts = aai_core::now().timestamp();
            let Some(sig) = aai_automation::webhook::sign(&secret, Some(ts), &bytes) else {
                return ActionOutcome::failed("the webhook body could not be signed", false);
            };
            req = req
                .header(SIGNATURE_HEADER, sig)
                .header(TIMESTAMP_HEADER, ts.to_string());
        }
        match req.body(bytes).send().await {
            Ok(resp) if resp.status().is_success() => {
                ActionOutcome::success(json!({ "status": resp.status().as_u16() }))
            }
            Ok(resp) => {
                let status = resp.status();
                ActionOutcome::failed(
                    format!("the webhook answered HTTP {}", status.as_u16()),
                    status.is_server_error() || status.as_u16() == 429,
                )
            }
            // The URL is the owner's own and is not secret; the error text
            // from the client names it, nothing more.
            Err(e) => ActionOutcome::failed(format!("the webhook could not be reached: {e}"), true),
        }
    }
}

/// What a webhook receives: the automation, the run and the event header,
/// plus only the id fields of the event payload.
pub(crate) fn webhook_body(ctx: &RunContext) -> Value {
    let ids: Map<String, Value> = ctx
        .trigger
        .payload
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| (k.as_str() == "id" || k.ends_with("_id")) && v.is_string())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "automation": { "id": ctx.workflow_id, "name": ctx.workflow_name },
        "run_id": ctx.run_id,
        "company_id": ctx.company,
        "event": ctx.trigger.event,
        "ids": ids,
    })
}

#[async_trait]
impl ActionExecutor for HookActions {
    async fn execute(&self, action: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        match action.kind.as_str() {
            START_AUTOMATION => self.start(action, ctx).await,
            POST_WEBHOOK => self.post(action, ctx).await,
            _ => self.inner.execute(action, ctx).await,
        }
    }
}

impl AppCore {
    /// Create an owner event hook from the "On event" form. Authorised and
    /// recorded like creating any automation; it starts switched off.
    pub async fn automation_create_hook(
        &self,
        actor: &Actor,
        hook: &HookSpec,
    ) -> CoreResult<Workflow> {
        let spec = hook.to_workflow().map_err(CoreError::Invalid)?;
        if let Some(c) = hook.company {
            self.org.get_company(c).await?;
        }
        if let aai_automation::hooks::HookAction::StartAutomation { workflow_id } = &hook.action {
            let target = self.automation.get(*workflow_id).await?;
            if target.spec.company != hook.company {
                return Err(CoreError::Invalid(
                    "a hook may only start automations of its own company".into(),
                ));
            }
        }
        self.security
            .require_and_record(
                actor,
                super::automation_action(hook.company),
                &super::automation_resource(hook.company),
                json!({ "automation": "create_hook", "event": hook.event, "action": hook.action }),
            )
            .await?;
        let outcome = self.automation.create(spec).await.map_err(CoreError::from);
        self.audit_automation_failure(actor, hook.company, "create_hook", &outcome)
            .await;
        outcome
    }
}
