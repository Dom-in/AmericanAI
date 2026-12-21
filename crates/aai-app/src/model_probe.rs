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
use aai_models::{
    CatalogError, CatalogStore, ModelKey, ProbeConfig, ProbeReport, Scope, ToolCheck, Verdict,
    run_probe,
};
use aai_staffing::Support;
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
}

/// What was measured of one model: the lab's latest probe, with tool use from
/// the check a person asked for when that is newer or the only answer. A
/// passed check never outweighs a provider that says "no tools": such a model
/// is not sent tools at all.
pub(crate) fn measured(
    lab: Option<&ProbeReport>,
    check: Option<&ToolCheck>,
    listed: Support,
) -> Option<aai_staffing::ProbeFacts> {
    let facts = lab.map(staffing_facts);
    let check = check
        .filter(|c| !(c.passed && listed == Support::No))
        .filter(|c| {
            lab.is_none_or(|l| {
                l.checks.tools.verdict == Verdict::Error || l.checks.finished_at < c.checked_at
            })
        });
    match check {
        Some(c) => Some(aai_staffing::ProbeFacts {
            tools: Some(c.passed),
            ..facts.unwrap_or_default()
        }),
        None => facts,
    }
}

/// Every model's latest tool check, keyed by account and model id.
pub(crate) async fn tool_checks_of(
    catalog: &CatalogStore,
) -> CoreResult<HashMap<(AccountId, String), ToolCheck>> {
    Ok(catalog
        .tool_checks()
        .await
        .map_err(catalog_err)?
        .into_iter()
        .map(|c| ((c.account_id, c.model_id.clone()), c))
        .collect())
}

/// The latest probe of every probed model, keyed by account and model id.
pub(crate) async fn probes_of(
    catalog: &CatalogStore,
) -> CoreResult<HashMap<(AccountId, String), ProbeReport>> {
    Ok(catalog
        .latest_probes()
        .await
        .map_err(catalog_err)?
        .into_iter()
        .map(|r| ((r.account_id, r.model_id.clone()), r))
        .collect())
}
