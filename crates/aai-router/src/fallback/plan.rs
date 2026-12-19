//! Pure choice logic: which candidate serves an employee's next turn.
//!
//! Input is the router's ranking ([`crate::select_candidates`] plus open
//! circuit breakers already moved to the exclusions), so only accounts the
//! router considers eligible appear here: enabled API accounts within their
//! spend limit and not resting. Nothing in this module widens that set.
//!
//! Walk, first usable wins:
//!
//! 1. the chain's steps in order. Within a step the owner's named account
//!    comes first, then **other accounts of the same provider offering the
//!    same model** (rotation before changing model), cheapest first among
//!    equally suitable ones;
//! 2. unless the chain is exclusive, any other configured cloud option, in the
//!    router's order with the same cost tie-break;
//! 3. when `local_last_resort` is on, a local model, even for an exclusive chain.
//!
//! Before the walk every option passes the employee's candidate filter; the
//! service turns "the filter refused every usable option" into
//! [`NoEligibleOption`], never a silent downgrade.

use super::chain::{ChainTarget, FallbackChain};
use super::cost::{CostClass, order_by_cost};
use super::steps::StepRules;
use crate::request::ModelRef;
use crate::selection::{Candidate, Exclusion, ExclusionReason};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// Where the chosen option came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "snake_case")]
pub enum ChoiceSource {
    /// A chain step (index into `entries`).
    Chain(usize),
    /// Another configured cloud option, after every step.
    AnyOption,
    /// A local model, when every cloud option is out.
    LocalLastResort,
}

/// The option chosen for the next turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub candidate: Candidate,
    pub source: ChoiceSource,
    /// The step named an account and another account of the same provider
    /// serves the same model instead.
    pub rotated_account: bool,
    /// Why the preferred step could not be used, when it was not.
    pub preferred_unavailable: Option<String>,
    /// The rules of the step served (defaults outside the chain).
    pub rules: StepRules,
}

impl Choice {
    /// Served by something other than the chain's first step.
    pub fn on_fallback(&self, chain: &FallbackChain) -> bool {
        !chain.entries.is_empty() && self.source != ChoiceSource::Chain(0)
    }
}

fn list(f: &mut fmt::Formatter<'_>, options: &[Exclusion]) -> fmt::Result {
    for (i, x) in options.iter().enumerate() {
        let sep = if i == 0 { "" } else { "; " };
        write!(
            f,
            "{sep}{} on \"{}\": {}",
            x.model_id, x.account_name, x.reason
        )?;
    }
    Ok(())
}

/// Every option was tried or ruled out. Lists each one and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionsExhausted {
    pub options: Vec<Exclusion>,
}

impl fmt::Display for OptionsExhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.options.is_empty() {
            return write!(
                f,
                "all options exhausted: no models are registered (connect an account and discover its models)"
            );
        }
        write!(f, "all options exhausted: ")?;
        list(f, &self.options)
    }
}

impl std::error::Error for OptionsExhausted {}

/// Usable options exist, but the employee's candidate filter refused all of
/// them. The run must wait for the owner rather than use a refused model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoEligibleOption {
    /// The refused options with the filter's reasons.
    pub refused: Vec<Exclusion>,
}

impl fmt::Display for NoEligibleOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "no eligible option, waiting for the owner: ")?;
        list(f, &self.refused)
    }
}

impl std::error::Error for NoEligibleOption {}

/// Why planning found nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum PlanError {
    Exhausted(OptionsExhausted),
    NoEligible(NoEligibleOption),
}

/// Everything the pure choice needs.
pub struct PlanInput<'a> {
    pub chain: &'a FallbackChain,
    /// The router's ranking, best first, breakers applied.
    pub candidates: &'a [Candidate],
    pub exclusions: &'a [Exclusion],
    pub providers: &'a HashMap<AccountId, ProviderKind>,
    /// Options that already failed for the current work.
    pub exclude: &'a [ModelRef],
    /// Options the candidate filter refused, with its reasons.
    pub refused: &'a HashMap<ModelRef, Vec<String>>,
    pub cost: &'a (dyn Fn(&Candidate) -> CostClass + Send + Sync),
}

pub fn choose(input: &PlanInput<'_>) -> Result<Choice, PlanError> {
    let chain = input.chain;
    let targets: Vec<ChainTarget> = chain
        .entries
        .iter()
        .map(|e| e.target.resolved(input.providers))
        .collect();
    let listed = |c: &Candidate| {
        targets
            .iter()
            .any(|t| t.matches(c.account_id, c.provider, &c.model_id))
    };
    let mut exclusions = input.exclusions.to_vec();
    let mut refused = Vec::new();
    let mut usable: Vec<&Candidate> = Vec::new();
    for c in input.candidates {
        let model = c.model_ref();
        let reason = if input.exclude.contains(&model) {
            Some(ExclusionReason::AlreadyFailed)
        } else if chain.only_listed && !listed(c) && !(c.local && chain.local_last_resort) {
            Some(ExclusionReason::NotInFallbackChain)
        } else if let Some(reasons) = input.refused.get(&model) {
            refused.push(exclusion(
                c,
                ExclusionReason::NotEligible {
                    reasons: reasons.clone(),
                },
            ));
            continue;
        } else {
            None
        };
        match reason {
            Some(reason) => exclusions.push(exclusion(c, reason)),
            None => usable.push(c),
        }
    }
    if usable.is_empty() {
        return Err(if refused.is_empty() {
            PlanError::Exhausted(OptionsExhausted {
                options: exclusions,
            })
        } else {
            PlanError::NoEligible(NoEligibleOption { refused })
        });
    }
    exclusions.extend(refused);

    let mut picked: Option<(ChoiceSource, &Candidate)> = None;
    for (i, target) in targets.iter().enumerate() {
        let serving: Vec<&Candidate> = usable
            .iter()
            .copied()
            .filter(|c| target.matches(c.account_id, c.provider, &c.model_id))
            .collect();
        let named = target
            .account_id
            .and_then(|a| serving.iter().copied().find(|c| c.account_id == a));
        if let Some(c) = named.or_else(|| order_by_cost(serving, input.cost).first().copied()) {
            picked = Some((ChoiceSource::Chain(i), c));
            break;
        }
    }
    if picked.is_none() && !chain.only_listed {
        let cloud: Vec<&Candidate> = usable.iter().copied().filter(|c| !c.local).collect();
        picked = order_by_cost(cloud, input.cost)
            .first()
            .map(|c| (ChoiceSource::AnyOption, *c));
    }
    if picked.is_none() && chain.local_last_resort {
        let local: Vec<&Candidate> = usable.iter().copied().filter(|c| c.local).collect();
        picked = order_by_cost(local, input.cost)
            .first()
            .map(|c| (ChoiceSource::LocalLastResort, *c));
    }
    let Some((source, candidate)) = picked else {
        // Usable options exist but none is allowed by the chain's settings.
        for c in usable {
            exclusions.push(exclusion(c, ExclusionReason::NotInFallbackChain));
        }
        return Err(PlanError::Exhausted(OptionsExhausted {
            options: exclusions,
        }));
    };
    let entry = match source {
        ChoiceSource::Chain(i) => Some(i),
        _ => None,
    };
    let rotated_account = entry
        .and_then(|i| targets[i].account_id)
        .is_some_and(|a| a != candidate.account_id);
    let preferred_unavailable = match targets.first() {
        Some(preferred) if entry != Some(0) => {
            Some(why_unavailable(preferred, &exclusions, input.providers))
        }
        _ => None,
    };
    Ok(Choice {
        candidate: candidate.clone(),
        source,
        rotated_account,
        preferred_unavailable,
        rules: entry
            .map(|i| chain.entries[i].rules.clone())
            .unwrap_or_default(),
    })
}

fn exclusion(c: &Candidate, reason: ExclusionReason) -> Exclusion {
    Exclusion {
        account_id: c.account_id,
        model_id: c.model_id.clone(),
        account_name: c.account_name.clone(),
        reason,
    }
}

/// A plain-language reason the (resolved) target has no usable option.
fn why_unavailable(
    target: &ChainTarget,
    exclusions: &[Exclusion],
    providers: &HashMap<AccountId, ProviderKind>,
) -> String {
    let mut reasons: Vec<String> = Vec::new();
    for x in exclusions {
        let matched = match providers.get(&x.account_id) {
            Some(p) => target.matches(x.account_id, *p, &x.model_id),
            None => {
                target.account_id == Some(x.account_id)
                    && target.model_id.as_deref().is_none_or(|m| m == x.model_id)
            }
        };
        let text = x.reason.to_string();
        if matched && !reasons.contains(&text) {
            reasons.push(text);
        }
    }
    if reasons.is_empty() {
        format!("{} is not offered by any connected account", target.label())
    } else {
        format!("{}: {}", target.label(), reasons.join("; "))
    }
}

/// After `failed` gave up for account reasons, move the remaining candidates
/// serving the same model on another account of the same provider to the
/// front, keeping rank order otherwise (stable).
pub fn prefer_same_model(remaining: &mut [Candidate], failed: &Candidate) {
    remaining.sort_by_key(|c| {
        !(c.provider == failed.provider
            && c.model_id == failed.model_id
            && c.account_id != failed.account_id)
    });
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
