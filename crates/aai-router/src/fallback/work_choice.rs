//! A model the owner chose for one kind of work (an automation), whoever does
//! it.
//!
//! [`Router::choose_for_work`] takes exactly that model while it can be used:
//! the same account limits, breakers and position rules apply as for any
//! other choice. When it cannot be used, the employee's own order decides,
//! but only among models that cost no more. A dearer model, or one whose
//! price is not known, never steps in; then nothing is chosen and the work
//! waits.
//!
//! The employee's own fallback state is left alone: that their automation's
//! model rests says nothing about the model they usually work with.

use super::chain::{ChainEntry, ChainTarget, FallbackChain};
use super::cost::{CostClass, cost_class, registered_cost_class};
use super::filter::Eligibility;
use super::plan::Choice;
use super::steps::StepRules;
use crate::error::RouterError;
use crate::request::{ModelRef, RoutingRequest};
use crate::router::Router;
use crate::selection::{Candidate, Exclusion, ExclusionReason};
use aai_core::id::EmployeeId;
use aai_gateway::{ModelInfo, ProviderAccount};

/// What narrows a choice beyond the employee's chain and position.
#[derive(Default)]
pub(super) struct Limits<'a> {
    /// Nothing but this model on this account.
    pub only: Option<&'a ModelRef>,
    /// Nothing that costs more than this.
    pub no_dearer_than: Option<CostClass>,
}

/// Whether `cost` is known to be no more than `than`. Free and local models
/// always are; an unknown price never is.
pub fn costs_no_more(cost: CostClass, than: CostClass) -> bool {
    match (cost, than) {
        (CostClass::Local | CostClass::Free, _) => true,
        (CostClass::Priced { per_mtok_usd: a }, CostClass::Priced { per_mtok_usd: b }) => a <= b,
        _ => false,
    }
}

impl Limits<'_> {
    pub(super) fn apply(
        &self,
        candidates: &mut Vec<Candidate>,
        exclusions: &mut Vec<Exclusion>,
        cost: &dyn Fn(&Candidate) -> CostClass,
    ) {
        candidates.retain(|c| {
            let reason = if self.only.is_some_and(|m| *m != c.model_ref()) {
                ExclusionReason::NotInFallbackChain
            } else if self
                .no_dearer_than
                .is_some_and(|than| !costs_no_more(cost(c), than))
            {
                ExclusionReason::CostsMoreThanChosen
            } else {
                return true;
            };
            exclusions.push(Exclusion {
                account_id: c.account_id,
                model_id: c.model_id.clone(),
                account_name: c.account_name.clone(),
                reason,
            });
            false
        });
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkChoice {
    pub choice: Choice,
    /// What the choice costs, as far as that is known.
    pub cost: CostClass,
    /// `None`: it is the chosen model. Otherwise why that one could not be used.
    pub stand_in: Option<ExclusionReason>,
}

fn exactly(model: &ModelRef) -> FallbackChain {
    let mut chain = FallbackChain::new(vec![ChainEntry {
        target: ChainTarget {
            model_id: Some(model.model_id.clone()),
            provider: None,
            account_id: Some(model.account_id),
        },
        rules: StepRules::default(),
    }]);
    chain.only_listed = true;
    chain.local_last_resort = false;
    chain
}

impl Router {
    /// What a model on an account costs, as far as that is known.
    pub fn cost_of(&self, account: &ProviderAccount, model: &ModelInfo) -> CostClass {
        registered_cost_class(account.provider, model, self.cost_catalog())
    }

    /// Why `employee` cannot use exactly `model` now; `None` when they can.
    /// Asks nothing of a provider and takes no trial of a resting model.
    pub async fn why_not(
        &self,
        employee: EmployeeId,
        model: &ModelRef,
        request: &RoutingRequest,
    ) -> Result<Option<ExclusionReason>, RouterError> {
        let mut request = request.clone();
        request.preferences.named_accounts.push(model.account_id);
        let selection = self.routed_selection(&request, false).await?.selection;
        if let Some(c) = selection
            .candidates
            .iter()
            .find(|c| c.model_ref() == *model)
        {
            return Ok(
                match self
                    .candidate_filter()
                    .check(employee, c)
                    .await
                    .map_err(RouterError::InvalidPolicy)?
                {
                    Eligibility::Eligible => None,
                    Eligibility::NotEligible { reasons } => {
                        Some(ExclusionReason::NotEligible { reasons })
                    }
                },
            );
        }
        if let Some(x) = selection
            .exclusions
            .into_iter()
            .find(|x| x.account_id == model.account_id && x.model_id == model.model_id)
        {
            return Ok(Some(x.reason));
        }
        let connected = self
            .gateway()
            .accounts()
            .await?
            .iter()
            .any(|a| a.id == model.account_id);
        Ok(Some(if connected {
            ExclusionReason::ModelUnavailable
        } else {
            ExclusionReason::AccountMissing
        }))
    }

    /// The model for a turn of work the owner chose `model` for, with what it
    /// was known to cost; nothing dearer stands in for it.
    /// Fails like [`Router::choose_for_employee`] when nothing is left.
    pub async fn choose_for_work(
        &self,
        employee: EmployeeId,
        (model, cost): (&ModelRef, CostClass),
        chain: &FallbackChain,
        request: &RoutingRequest,
        exclude: &[ModelRef],
    ) -> Result<WorkChoice, RouterError> {
        let class = |c: &Candidate| cost_class(c, self.cost_catalog());
        if !exclude.contains(model) {
            let only = Limits {
                only: Some(model),
                ..Limits::default()
            };
            match self
                .plan_choice(employee, &exactly(model), request, exclude, &only)
                .await
            {
                Ok((choice, _)) => {
                    return Ok(WorkChoice {
                        cost: class(&choice.candidate),
                        choice,
                        stand_in: None,
                    });
                }
                Err(RouterError::OptionsExhausted(_) | RouterError::NoEligibleOption(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let why = self
            .why_not(employee, model, request)
            .await?
            // Nothing rules it out in general: it failed for this very work,
            // or its one trial after a rest was just taken.
            .unwrap_or(ExclusionReason::AlreadyFailed);
        let limits = Limits {
            only: None,
            no_dearer_than: Some(cost),
        };
        let mut without = exclude.to_vec();
        without.push(model.clone());
        let (choice, _) = self
            .plan_choice(employee, chain, request, &without, &limits)
            .await?;
        Ok(WorkChoice {
            cost: class(&choice.candidate),
            choice,
            stand_in: Some(why),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_price_known_to_be_no_higher_may_stand_in() {
        let priced = |p| CostClass::Priced { per_mtok_usd: p };
        for free in [CostClass::Local, CostClass::Free] {
            for than in [
                CostClass::Local,
                CostClass::Free,
                priced(1.0),
                CostClass::Unknown,
            ] {
                assert!(costs_no_more(free, than));
            }
        }
        assert!(costs_no_more(priced(1.0), priced(1.0)));
        assert!(!costs_no_more(priced(1.1), priced(1.0)));
        for than in [CostClass::Free, CostClass::Local, CostClass::Unknown] {
            assert!(!costs_no_more(priced(0.1), than));
        }
        for than in [CostClass::Free, priced(100.0), CostClass::Unknown] {
            assert!(!costs_no_more(CostClass::Unknown, than));
        }
    }
}
