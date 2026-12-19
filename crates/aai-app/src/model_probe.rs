//! The local-model capability probe (FG-08): run it for one model on one
//! account when the owner asks (the Local AI screen's "Run probe"), store
//! the result in the catalogue, and hand staffing what it measured.
//!
//! Only loopback endpoints are probed (`aai_gateway::probe_allowed`). For a
//! cloud model the answer is "not run": every probe request would cost money.

use crate::AppCore;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::ProbeRefusal;
use aai_models::{CatalogError, ModelKey, ProbeConfig, ProbeReport, Scope, Verdict, run_probe};
use serde::Serialize;
use std::collections::HashMap;

/// What a probe request did.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProbeRun {
    Ran {
        report: Box<ProbeReport>,
    },
    /// Refused before any request was sent.
    NotRun {
        refusal: ProbeRefusal,
        message: String,
    },
}

fn catalog_err(e: CatalogError) -> CoreError {
    match e {
        CatalogError::Invalid(m) => CoreError::Invalid(m),
        CatalogError::NotFound { model_id } => CoreError::NotFound {
            entity: "catalog model",
            id: model_id,
        },
        other => CoreError::Storage(other.to_string()),
    }
}

fn verdict(v: Verdict) -> Option<bool> {
    match v {
        Verdict::Passed => Some(true),
        Verdict::Failed => Some(false),
        Verdict::Error => None,
    }
}

/// What staffing needs from one stored probe run.
pub fn staffing_facts(r: &ProbeReport) -> aai_staffing::ProbeFacts {
    aai_staffing::ProbeFacts {
        tools: verdict(r.checks.tools.verdict),
        structured_output: verdict(r.checks.structured_output.verdict),
        context_passed: r.checks.context.passed_tokens,
        context_failed_at: r.checks.context.failed_at,
    }
}

impl AppCore {
    /// Probe `model_id` on account `id`. The model must be known for the
    /// account (listed or added by hand).
    pub async fn probe_model(
        &self,
        id: AccountId,
        model_id: &str,
        cfg: &ProbeConfig,
    ) -> CoreResult<ProbeRun> {
        let model_id = model_id.trim();
        let (account, provider) = match self.gateway.probe_provider(id).await? {
            Ok(found) => found,
            Err(refusal) => {
                return Ok(ProbeRun::NotRun {
                    message: refusal.message(),
                    refusal,
                });
            }
        };
        let registered = self
            .gateway
            .models(Some(id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model_id);
        let key = ModelKey::new(Scope::account(id, account.provider), model_id);
        let catalogued = self.catalog.get(&key).await.map_err(catalog_err)?;
        let listed_window = match (&registered, &catalogued) {
            (Some(r), _) if r.info.context_window.is_some() => r.info.context_window,
            (_, Some(c)) => c.context_window,
            (Some(_), None) => None,
            (None, None) => {
                return Err(CoreError::NotFound {
                    entity: "model on this account",
                    id: model_id.to_string(),
                });
            }
        };
        let checks = run_probe(provider.as_ref(), model_id, cfg, listed_window).await;
        let report = self
            .catalog
            .record_probe(id, account.provider, model_id, &checks)
            .await
            .map_err(catalog_err)?;
        Ok(ProbeRun::Ran {
            report: Box::new(report),
        })
    }

    /// The latest probe of every model that was probed.
    pub async fn probe_results(&self) -> CoreResult<Vec<ProbeReport>> {
        self.catalog.latest_probes().await.map_err(catalog_err)
    }

    /// Probe results keyed the way staffing keys models (provider kind and
    /// model id), for `ModelFacts::probe` when the staffing pool is built.
    /// When one model was probed on several accounts of the same kind, a
    /// failed check on any of them wins: staffing must not rely on it.
    pub async fn staffing_probe_facts(
        &self,
    ) -> CoreResult<HashMap<aai_staffing::ModelKey, aai_staffing::ProbeFacts>> {
        let mut out: HashMap<aai_staffing::ModelKey, aai_staffing::ProbeFacts> = HashMap::new();
        for r in self.probe_results().await? {
            let key = aai_staffing::ModelKey::new(kind_str(r.provider)?, &r.model_id);
            let facts = staffing_facts(&r);
            out.entry(key)
                .and_modify(|f| {
                    f.tools = worst(f.tools, facts.tools);
                    f.structured_output = worst(f.structured_output, facts.structured_output);
                    if facts.context_failed_at.is_some() && f.context_failed_at.is_none() {
                        f.context_failed_at = facts.context_failed_at;
                        f.context_passed = facts.context_passed;
                    }
                })
                .or_insert(facts);
        }
        Ok(out)
    }
}

/// The snake_case provider kind, as the gateway stores it (e.g. `"lm_studio"`).
fn kind_str(k: aai_gateway::ProviderKind) -> CoreResult<String> {
    match serde_json::to_value(k) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        _ => Err(CoreError::Storage(format!(
            "provider kind {k:?} has no name"
        ))),
    }
}

fn worst(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), _) | (_, Some(true)) => Some(true),
        _ => None,
    }
}
