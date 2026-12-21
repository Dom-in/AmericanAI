//! Candidate selection: a pure function from a snapshot of the world to a
//! ranked list of models that can serve a request.
//!
//! No I/O happens here. The [`crate::Router`] gathers a [`Snapshot`] (accounts,
//! models, statistics, month-to-date spend, current time) and this module
//! filters and ranks it. That keeps the decision logic deterministic, cheap to
//! test exhaustively, and reusable for "why this model?" explanations.

mod chatgpt_plan;
mod practice;
mod rules;
mod types;

use rules::*;
pub use types::*;

use crate::context::fit_request;
use crate::request::{Requirements, RoutingRequest};
use crate::stats::ModelStats;
use aai_core::id::AccountId;
use aai_gateway::effort::counted_output;
use aai_gateway::{Pricing, ProviderAccount, ProviderKind, RegisteredModel, Support};
use std::cmp::Ordering;
use std::collections::HashMap;

/// A model that passed every filter, before scoring.
struct Eligible<'a> {
    account: &'a ProviderAccount,
    model: &'a RegisteredModel,
    stats: Option<&'a ModelStats>,
    estimated_cost_usd: Option<f64>,
    confirmed_capabilities: usize,
    needs_context_fitting: bool,
    pinned: bool,
}

/// Filter and rank every registered model for `request`.
///
/// `streaming` adds the streaming capability to the hard requirements.
///
/// Ordering of the result: pinned candidates first; then candidates whose
/// required capabilities are all confirmed before those with unknown support;
/// then candidates that fit the conversation as-is before those needing
/// context trimming; then by score, highest first. Ties break on account
/// priority, then ids, so the order is deterministic.
pub fn select_candidates(
    request: &RoutingRequest,
    streaming: bool,
    snapshot: &Snapshot,
    config: &SelectionConfig,
) -> Selection {
    let requirements = request.requirements(streaming);
    let task_kind = request.normalized_task_kind();
    let accounts: HashMap<AccountId, &ProviderAccount> =
        snapshot.accounts.iter().map(|a| (a.id, a)).collect();
    let stats: HashMap<(AccountId, &str), &ModelStats> = snapshot
        .stats
        .iter()
        .filter(|s| s.task_kind == task_kind)
        .map(|s| ((s.account_id, s.model_id.as_str()), s))
        .collect();

    let barred = chatgpt_plan::barred_accounts(&request.preferences, &snapshot.accounts);
    let practice = practice::barred_accounts(&request.preferences, &snapshot.accounts);
    let mut fit_cache: HashMap<u32, bool> = HashMap::new();
    let mut eligible: Vec<Eligible<'_>> = Vec::new();
    let mut exclusions: Vec<Exclusion> = Vec::new();

    for model in &snapshot.models {
        let account = accounts.get(&model.account_id).copied();
        let mut can_fit = |window: u32| {
            *fit_cache.entry(window).or_insert_with(|| {
                let budget = window.saturating_sub(requirements.reserved_output_tokens);
                budget > 0 && fit_request(&request.chat, budget, config.fit).is_ok()
            })
        };
        match check(
            request,
            &requirements,
            snapshot,
            account,
            model,
            &mut can_fit,
        )
        .and_then(|fits| {
            if barred.contains(&model.account_id) {
                Err(ExclusionReason::NeedsOwnerChoice)
            } else if practice.contains(&model.account_id) {
                Err(ExclusionReason::PracticeMode)
            } else {
                Ok(fits)
            }
        }) {
            Ok(needs_context_fitting) => {
                // `check` only succeeds when the account exists.
                let Some(account) = account else { continue };
                let prefs = &request.preferences;
                let pin_set = prefs.pinned_account.is_some() || prefs.pinned_model.is_some();
                let pinned = pin_set
                    && prefs.pinned_account.is_none_or(|a| a == account.id)
                    && prefs
                        .pinned_model
                        .as_deref()
                        .is_none_or(|m| m == model.info.model_id);
                eligible.push(Eligible {
                    account,
                    model,
                    stats: stats
                        .get(&(model.account_id, model.info.model_id.as_str()))
                        .copied(),
                    estimated_cost_usd: estimate_cost(
                        model.info.pricing.as_ref(),
                        &requirements,
                        request,
                        account.provider,
                        model.info.max_output_tokens,
                    ),
                    confirmed_capabilities: requirements
                        .capabilities
                        .iter()
                        .filter(|c| c.support_in(&model.info.capabilities) == Support::Yes)
                        .count(),
                    needs_context_fitting,
                    pinned,
                });
            }
            Err(reason) => exclusions.push(Exclusion {
                account_id: model.account_id,
                model_id: model.info.model_id.clone(),
                account_name: account.map(|a| a.display_name.clone()).unwrap_or_default(),
                reason,
            }),
        }
    }

    let mut candidates = score(request, &requirements, &task_kind, &eligible, config);
    let priority: HashMap<AccountId, i64> = eligible
        .iter()
        .map(|e| (e.account.id, e.account.priority))
        .collect();
    candidates.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.capability_certain.cmp(&a.capability_certain))
            .then(a.needs_context_fitting.cmp(&b.needs_context_fitting))
            .then(b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal))
            .then(
                priority
                    .get(&a.account_id)
                    .cmp(&priority.get(&b.account_id)),
            )
            .then(a.account_id.cmp(&b.account_id))
            .then(a.model_id.cmp(&b.model_id))
    });
    Selection {
        requirements,
        candidates,
        exclusions,
    }
}

/// Estimated cost of the request on a model: prompt estimate at the input
/// price plus the whole output reserve at the output price. The reserve is
/// at least the output limit `kind`'s adapter sends (Anthropic always sends
/// one; a thinking level raises it), so what is counted covers what is sent.
fn estimate_cost(
    pricing: Option<&Pricing>,
    requirements: &Requirements,
    request: &RoutingRequest,
    kind: ProviderKind,
    model_max: Option<u32>,
) -> Option<f64> {
    let reserve = requirements.reserved_output_tokens;
    // Under a cost ceiling the limit set on the request is what is sent, so
    // it is what is counted.
    let output_tokens = match crate::cost_ceiling::capped_limit(request, model_max) {
        Some(limit) => limit,
        None => counted_output(kind, &request.chat, reserve).max(reserve),
    };
    pricing.map(|p| {
        (f64::from(requirements.estimated_input_tokens) * p.input_per_mtok
            + f64::from(output_tokens) * p.output_per_mtok)
            / 1_000_000.0
    })
}

#[cfg(test)]
mod tests;
