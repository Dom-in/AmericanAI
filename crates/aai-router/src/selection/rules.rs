//! The filters, scoring and explanations applied to each model.

use super::*;
use crate::fallback::{BreakerScope, FailureKind};
use crate::request::{Requirements, RoutingRequest};
use crate::scoring::{self, ScoreBreakdown, ScoringWeights};
use aai_gateway::{HealthStatus, ProviderAccount, RegisteredModel, Support};
use std::cmp::Ordering;

/// Apply every filter to one model. `Ok(needs_context_fitting)` when eligible.
pub(super) fn check(
    request: &RoutingRequest,
    requirements: &Requirements,
    snapshot: &Snapshot,
    account: Option<&ProviderAccount>,
    model: &RegisteredModel,
    can_fit: &mut dyn FnMut(u32) -> bool,
) -> Result<bool, ExclusionReason> {
    use ExclusionReason::*;
    let prefs = &request.preferences;
    let info = &model.info;
    let Some(account) = account else {
        return Err(AccountMissing);
    };

    // 1. The user's explicit constraints.
    if prefs.excluded_accounts.contains(&account.id) {
        return Err(AccountExcluded);
    }
    if prefs.excluded_providers.contains(&account.provider) {
        return Err(ProviderExcluded {
            provider: account.provider,
        });
    }
    if prefs.excluded_models.contains(&info.model_id) {
        return Err(ModelExcluded);
    }
    if let Some(group) = &prefs.account_group
        && account.account_group.as_deref() != Some(group.as_str())
    {
        return Err(WrongAccountGroup {
            required: group.clone(),
        });
    }
    if prefs.local_only && !account.provider.descriptor().local {
        return Err(NotLocal);
    }

    // 2. Properties of the model that waiting will not change.
    if model.overrides.disabled {
        return Err(ModelDisabled);
    }
    if !model.available {
        return Err(ModelUnavailable);
    }
    for capability in &requirements.capabilities {
        if capability.support_in(&info.capabilities) == Support::No {
            return Err(MissingCapability {
                capability: *capability,
            });
        }
    }
    if let (Some(tier), Some(max)) = (model.overrides.tier, prefs.max_tier)
        && tier > max
    {
        return Err(TierAboveMax { tier, max });
    }
    let mut needs_context_fitting = false;
    if let Some(window) = info.context_window {
        let needed = requirements.min_context_tokens;
        if window < needed {
            // An explicit minimum is a demand for window size, not prompt size:
            // trimming the conversation cannot satisfy it.
            let explicit_minimum = request.min_context_tokens.unwrap_or(0);
            if window < explicit_minimum || !request.allow_context_fitting || !can_fit(window) {
                return Err(ContextTooSmall { window, needed });
            }
            needs_context_fitting = true;
        }
    }
    match (
        estimate_cost(
            info.pricing.as_ref(),
            requirements,
            request,
            account.provider,
            info.max_output_tokens,
        ),
        prefs.max_cost_per_request_usd,
    ) {
        (Some(estimated_usd), Some(cap_usd)) if estimated_usd > cap_usd => {
            return Err(OverCostCap {
                estimated_usd,
                cap_usd,
            });
        }
        (None, _) if prefs.require_known_pricing => return Err(UnknownPricing),
        _ => {}
    }

    // 3. The state of the account right now.
    if !account.enabled {
        return Err(AccountDisabled);
    }
    if let Some(limit_usd) = account.monthly_limit_usd {
        let spent_usd = snapshot
            .month_spend_usd
            .get(&account.id)
            .copied()
            .unwrap_or(0.0);
        if spent_usd >= limit_usd {
            return Err(MonthlyLimitReached {
                limit_usd,
                spent_usd,
            });
        }
    }
    if !account.is_usable_at(snapshot.now) {
        // A rejected key does not get better by waiting: say what is missing.
        if matches!(
            account.health.last_error_kind.as_deref(),
            Some("auth" | "missing_credential")
        ) {
            return Err(CircuitOpen {
                scope: BreakerScope::Account,
                until: account.health.unavailable_until,
                cause: FailureKind::Auth,
                needs_owner: true,
            });
        }
        // `is_usable_at` is false here only because of a cooldown.
        return Err(AccountCoolingDown {
            until: account.health.unavailable_until.unwrap_or(snapshot.now),
        });
    }
    Ok(needs_context_fitting)
}

/// Score every eligible model. Cost, speed and priority are relative to the
/// other eligible models, so this runs over the whole set at once.
pub(super) fn score(
    request: &RoutingRequest,
    requirements: &Requirements,
    task_kind: &str,
    eligible: &[Eligible<'_>],
    config: &SelectionConfig,
) -> Vec<Candidate> {
    let weights = config
        .weights
        .unwrap_or_else(|| ScoringWeights::for_objective(request.objective));
    let min_max = |values: &mut dyn Iterator<Item = f64>| {
        values.fold(None, |acc: Option<(f64, f64)>, v| {
            Some(acc.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
        })
    };
    let cost_range = min_max(&mut eligible.iter().filter_map(|e| e.estimated_cost_usd));
    let latencies: Vec<Option<f64>> = eligible
        .iter()
        .map(|e| scoring::trusted_latency_ms(e.stats, config.min_samples))
        .collect();
    let fastest = min_max(&mut latencies.iter().flatten().copied()).map(|(lo, _)| lo);
    let measured = latencies.iter().flatten().count();
    let priority_range = eligible.iter().fold(None, |acc: Option<(i64, i64)>, e| {
        let p = e.account.priority;
        Some(acc.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
    });

    eligible
        .iter()
        .zip(&latencies)
        .map(|(e, latency)| {
            let info = &e.model.info;
            let tier = e.model.overrides.tier;
            let required = requirements.capabilities.len();
            let breakdown = ScoreBreakdown {
                capability: scoring::capability_score(e.confirmed_capabilities, required),
                tier_fit: scoring::tier_fit_score(tier, request.complexity, request.objective),
                cost: scoring::cost_score(e.estimated_cost_usd, cost_range),
                speed: scoring::speed_score(*latency, fastest, measured),
                reliability: scoring::reliability_score(
                    e.stats,
                    config.min_samples,
                    config.prior_strength,
                ),
                priority: scoring::priority_score(
                    e.account.priority,
                    priority_range.unwrap_or((0, 0)),
                ),
                strengths: scoring::strengths_score(&e.model.overrides.strengths, task_kind),
                health: scoring::health_score(e.account.health.status),
                preferred: scoring::preferred_score(
                    &info.model_id,
                    &request.preferences.preferred_models,
                    e.account.default_model.as_deref(),
                ),
                weights,
                total: 0.0,
            }
            .finalize();
            let capability_certain = e.confirmed_capabilities == required;
            Candidate {
                account_id: e.account.id,
                model_id: info.model_id.clone(),
                account_name: e.account.display_name.clone(),
                model_name: info.display_name.clone(),
                provider: e.account.provider,
                local: e.account.provider.descriptor().local,
                context_window: info.context_window,
                max_output_tokens: info.max_output_tokens,
                pricing: info.pricing.clone(),
                estimated_cost_usd: e.estimated_cost_usd,
                tier,
                pinned: e.pinned,
                capability_certain,
                needs_context_fitting: e.needs_context_fitting,
                score: breakdown.total,
                reasons: reasons(
                    request,
                    requirements,
                    task_kind,
                    e,
                    *latency,
                    &breakdown,
                    config,
                ),
                breakdown,
            }
        })
        .collect()
}

/// Plain-language notes explaining a candidate's standing.
pub(super) fn reasons(
    request: &RoutingRequest,
    requirements: &Requirements,
    task_kind: &str,
    e: &Eligible<'_>,
    latency: Option<f64>,
    breakdown: &ScoreBreakdown,
    config: &SelectionConfig,
) -> Vec<String> {
    let mut out = Vec::new();
    if e.pinned {
        out.push("pinned by the user: tried first".to_string());
    }
    if request
        .preferences
        .preferred_models
        .contains(&e.model.info.model_id)
    {
        out.push("on the user's preferred models list".to_string());
    }
    if e.account.default_model.as_deref() == Some(e.model.info.model_id.as_str()) {
        out.push("set as this account's default model".to_string());
    }
    let unknown: Vec<&str> = requirements
        .capabilities
        .iter()
        .filter(|c| c.support_in(&e.model.info.capabilities) == Support::Unknown)
        .map(|c| c.label())
        .collect();
    if !unknown.is_empty() {
        out.push(format!(
            "support for {} is unconfirmed: ranked below models with confirmed support",
            unknown.join(", ")
        ));
    } else if !requirements.capabilities.is_empty() {
        out.push("all required capabilities confirmed".to_string());
    }
    match e.model.overrides.tier {
        Some(tier) => {
            let target = request.complexity.target_tier();
            let fit = match tier.cmp(&target) {
                Ordering::Less => "below",
                Ordering::Equal => "matches",
                Ordering::Greater => "above",
            };
            out.push(format!(
                "tier {tier} {fit} the tier {target} this work calls for"
            ));
        }
        None => out.push("no tier set for this model: quality treated as neutral".to_string()),
    }
    match e.estimated_cost_usd {
        Some(0.0) => out.push("no per-token charge".to_string()),
        Some(cost) => out.push(format!("estimated cost up to ${cost:.4} for this request")),
        None => out.push("price unknown: not assumed to be free".to_string()),
    }
    match e.stats {
        Some(s) if s.requests >= config.min_samples.max(1) => {
            let rate = s.success_rate().unwrap_or(0.0) * 100.0;
            out.push(format!(
                "{rate:.0}% of {} \"{task_kind}\" requests succeeded",
                s.requests
            ));
        }
        Some(s) => out.push(format!(
            "only {} of {} samples needed for \"{task_kind}\": history not used yet",
            s.requests,
            config.min_samples.max(1)
        )),
        None => out.push(format!("no history for \"{task_kind}\" yet")),
    }
    if let Some(s) = e
        .stats
        .filter(|s| s.verified_total() >= config.min_samples.max(1))
    {
        out.push(format!(
            "{} of {} verified results passed review",
            s.verified_passes,
            s.verified_total()
        ));
    }
    if let Some(ms) = latency {
        out.push(format!("average latency {ms:.0} ms"));
    }
    if breakdown.strengths > 0.0 {
        out.push(format!("marked as strong at \"{task_kind}\""));
    }
    match e.account.health.status {
        HealthStatus::Degraded => out.push("account recently had transient failures".to_string()),
        HealthStatus::Unavailable => out.push("account just came out of a cooldown".to_string()),
        HealthStatus::Healthy | HealthStatus::Unknown => {}
    }
    if e.needs_context_fitting {
        out.push("conversation must be trimmed to fit this model's context window".to_string());
    }
    out
}
