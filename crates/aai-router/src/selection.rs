//! Candidate selection: a pure function from a snapshot of the world to a
//! ranked list of models that can serve a request.
//!
//! No I/O happens here. The [`crate::Router`] gathers a [`Snapshot`] (accounts,
//! models, statistics, month-to-date spend, current time) and this module
//! filters and ranks it. That keeps the decision logic deterministic, cheap to
//! test exhaustively, and reusable for "why this model?" explanations.

use crate::context::{FitOptions, fit_request};
use crate::request::{Capability, ModelRef, Requirements, RoutingRequest};
use crate::scoring::{self, ScoreBreakdown, ScoringWeights};
use crate::stats::ModelStats;
use aai_core::id::AccountId;
use aai_gateway::{HealthStatus, Pricing, ProviderAccount, ProviderKind, RegisteredModel, Support};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;

/// Everything selection needs to know, captured at one instant.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub accounts: Vec<ProviderAccount>,
    pub models: Vec<RegisteredModel>,
    /// Statistics rows; only those matching the request's task kind are used.
    pub stats: Vec<ModelStats>,
    /// Known spend per account since the start of the current month.
    pub month_spend_usd: HashMap<AccountId, f64>,
    pub now: DateTime<Utc>,
}

/// Tunables for selection and scoring.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SelectionConfig {
    /// History is ignored until a model has this many samples for the task kind.
    pub min_samples: u64,
    /// Pseudo-samples pulling measured rates towards neutral (see `ModelStats`).
    pub prior_strength: f64,
    /// Replace the objective's default weights.
    pub weights: Option<ScoringWeights>,
    /// How context fitting trims a conversation for a smaller model.
    pub fit: FitOptions,
}

impl Default for SelectionConfig {
    fn default() -> Self {
        Self {
            min_samples: 5,
            prior_strength: 5.0,
            weights: None,
            fit: FitOptions::default(),
        }
    }
}

/// A model that may serve the request, with the reasoning behind its rank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub account_id: AccountId,
    pub model_id: String,
    pub account_name: String,
    pub model_name: String,
    pub provider: ProviderKind,
    /// Runs on the user's own hardware.
    pub local: bool,
    pub context_window: Option<u32>,
    pub pricing: Option<Pricing>,
    /// Estimated cost of this request (prompt estimate plus the full output
    /// reserve). `None` when pricing is unknown; never assumed to be zero.
    pub estimated_cost_usd: Option<f64>,
    /// User-assigned tier, if any.
    pub tier: Option<u8>,
    /// Matches the user's pin: always ranked first.
    pub pinned: bool,
    /// Every required capability is confirmed. Candidates with merely
    /// "unknown" support rank below all candidates with confirmed support.
    pub capability_certain: bool,
    /// The conversation must be trimmed to fit this model's context window.
    /// Such candidates rank below all candidates that fit as-is.
    pub needs_context_fitting: bool,
    /// Weighted score in `0.0..=1.0`; equals `breakdown.total`.
    pub score: f64,
    pub breakdown: ScoreBreakdown,
    /// Human-readable notes for the UI's "why this model?".
    pub reasons: Vec<String>,
}

impl Candidate {
    pub fn model_ref(&self) -> ModelRef {
        ModelRef::new(self.account_id, self.model_id.clone())
    }
}

/// Why a model was not eligible. Each excluded model reports one reason: the
/// most permanent one that applies (a model without vision is reported as
/// such even if its account is also cooling down).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExclusionReason {
    AccountMissing,
    AccountExcluded,
    ProviderExcluded {
        provider: ProviderKind,
    },
    ModelExcluded,
    WrongAccountGroup {
        required: String,
    },
    NotLocal,
    ModelDisabled,
    ModelUnavailable,
    MissingCapability {
        capability: Capability,
    },
    TierAboveMax {
        tier: u8,
        max: u8,
    },
    ContextTooSmall {
        window: u32,
        needed: u32,
    },
    OverCostCap {
        estimated_usd: f64,
        cap_usd: f64,
    },
    UnknownPricing,
    AccountDisabled,
    MonthlyLimitReached {
        limit_usd: f64,
        spent_usd: f64,
    },
    AccountCoolingDown {
        until: DateTime<Utc>,
    },
    /// A circuit breaker on this model, its account or its provider is open
    /// (see [`crate::fallback`]). `until` is `None` when the owner must act.
    CircuitOpen {
        scope: crate::fallback::BreakerScope,
        until: Option<DateTime<Utc>>,
        cause: crate::fallback::FailureKind,
        needs_owner: bool,
    },
    /// The caller reported this model as already failed for the current work.
    AlreadyFailed,
    /// The owner allows only the models in the employee's fallback chain.
    NotInFallbackChain,
    /// The employee's candidate filter refused this model (e.g. too weak for the position).
    NotEligible {
        reasons: Vec<String>,
    },
}

impl fmt::Display for ExclusionReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AccountMissing => write!(f, "account no longer exists"),
            Self::AccountExcluded => write!(f, "account excluded by preferences"),
            Self::ProviderExcluded { provider } => write!(
                f,
                "provider {} excluded by preferences",
                provider.descriptor().name
            ),
            Self::ModelExcluded => write!(f, "model excluded by preferences"),
            Self::WrongAccountGroup { required } => {
                write!(f, "account not in group \"{required}\"")
            }
            Self::NotLocal => write!(f, "not a local model (local only requested)"),
            Self::ModelDisabled => write!(f, "model disabled by user"),
            Self::ModelUnavailable => write!(f, "model no longer offered by its account"),
            Self::MissingCapability { capability } => {
                write!(f, "no {} support", capability.label())
            }
            Self::TierAboveMax { max, .. } => {
                write!(f, "model tier above the allowed maximum of {max}")
            }
            Self::ContextTooSmall { needed, .. } => {
                write!(f, "context window too small (about {needed} tokens needed)")
            }
            Self::OverCostCap { cap_usd, .. } => {
                write!(f, "estimated cost above the ${cap_usd} per-request cap")
            }
            Self::UnknownPricing => write!(f, "pricing unknown (known pricing required)"),
            Self::AccountDisabled => write!(f, "account disabled"),
            Self::MonthlyLimitReached { limit_usd, .. } => {
                write!(f, "account reached its ${limit_usd} monthly spend limit")
            }
            Self::AccountCoolingDown { until } => {
                write!(f, "account in cooldown until {} UTC", until.format("%H:%M"))
            }
            Self::CircuitOpen {
                scope,
                until,
                cause,
                needs_owner,
            } => match (needs_owner, until) {
                (true, _) | (false, None) => write!(
                    f,
                    "{} paused after {cause}: needs the owner's attention",
                    scope.as_str()
                ),
                (false, Some(until)) => write!(
                    f,
                    "{} paused after {cause} until {} UTC",
                    scope.as_str(),
                    until.format("%H:%M")
                ),
            },
            Self::AlreadyFailed => write!(f, "already failed for this work"),
            Self::NotInFallbackChain => write!(f, "not in the employee's fallback chain"),
            Self::NotEligible { reasons } => {
                write!(f, "not eligible for this employee: {}", reasons.join("; "))
            }
        }
    }
}

/// One excluded model and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exclusion {
    pub account_id: AccountId,
    pub model_id: String,
    /// Empty when the account no longer exists.
    pub account_name: String,
    pub reason: ExclusionReason,
}

/// No model can serve the request. `Display` explains which filters removed
/// the models, e.g. "3 models excluded: no vision support; 2 excluded: account
/// in cooldown until 14:32 UTC".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoRoute {
    pub exclusions: Vec<Exclusion>,
}

impl NoRoute {
    /// Exclusion reasons with how many models each removed, most common first.
    pub fn reason_counts(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for e in &self.exclusions {
            let text = e.reason.to_string();
            match counts.iter_mut().find(|(t, _)| *t == text) {
                Some((_, n)) => *n += 1,
                None => counts.push((text, 1)),
            }
        }
        // Stable sort: ties keep first-seen order.
        counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        counts
    }
}

impl fmt::Display for NoRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.exclusions.is_empty() {
            return write!(
                f,
                "no model can serve this request: no models are registered (connect an account and discover its models)"
            );
        }
        write!(f, "no model can serve this request: ")?;
        for (i, (reason, n)) in self.reason_counts().iter().enumerate() {
            if i == 0 {
                write!(
                    f,
                    "{n} {} excluded: {reason}",
                    if *n == 1 { "model" } else { "models" }
                )?;
            } else {
                write!(f, "; {n} excluded: {reason}")?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for NoRoute {}

/// Outcome of selection: ranked candidates plus everything that was excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub requirements: Requirements,
    /// Best first.
    pub candidates: Vec<Candidate>,
    pub exclusions: Vec<Exclusion>,
}

impl Selection {
    /// The ranked candidates, or a [`NoRoute`] explaining why there are none.
    pub fn into_candidates(self) -> Result<Vec<Candidate>, NoRoute> {
        if self.candidates.is_empty() {
            Err(NoRoute {
                exclusions: self.exclusions,
            })
        } else {
            Ok(self.candidates)
        }
    }
}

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
        ) {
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
                    estimated_cost_usd: estimate_cost(model.info.pricing.as_ref(), &requirements),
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
/// price plus the whole output reserve at the output price.
fn estimate_cost(pricing: Option<&Pricing>, requirements: &Requirements) -> Option<f64> {
    pricing.map(|p| {
        (f64::from(requirements.estimated_input_tokens) * p.input_per_mtok
            + f64::from(requirements.reserved_output_tokens) * p.output_per_mtok)
            / 1_000_000.0
    })
}

/// Apply every filter to one model. `Ok(needs_context_fitting)` when eligible.
fn check(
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
        estimate_cost(info.pricing.as_ref(), requirements),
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
        // `is_usable_at` is false here only because of a cooldown.
        return Err(AccountCoolingDown {
            until: account.health.unavailable_until.unwrap_or(snapshot.now),
        });
    }
    Ok(needs_context_fitting)
}

/// Score every eligible model. Cost, speed and priority are relative to the
/// other eligible models, so this runs over the whole set at once.
fn score(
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
fn reasons(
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

#[cfg(test)]
mod tests;
