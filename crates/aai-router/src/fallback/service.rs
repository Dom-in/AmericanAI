//! The router's failover API for employee runs: chains and choosing.
//! Reporting outcomes lives in [`super::reporting`].

use super::breaker::{AfterSuccess, Breaker, BreakerPhase};
use super::chain::FallbackChain;
use super::cost::cost_class;
use super::filter::Eligibility;
use super::plan::{self, Choice, PlanError, PlanInput};
use super::state_store::{FallbackState, StateChange};
use super::work_choice::Limits;
use super::{BreakerStore, CandidateFilter, CostCatalog, StateStore};
use crate::error::RouterError;
use crate::request::{ModelRef, RoutingRequest};
use crate::router::Router;
use crate::selection::{Candidate, Exclusion, ExclusionReason, Selection};
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{HealthStatus, ProviderAccount, ProviderKind};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Settings key of the owner's global default chain, used for every employee
/// without a chain of its own.
pub const DEFAULT_CHAIN_KEY: &str = "router.default_fallback_chain";

/// A selection with breakers applied, plus what fallback planning needs.
pub(crate) struct RoutedSelection {
    pub selection: Selection,
    pub providers: HashMap<AccountId, ProviderKind>,
    /// Every breaker row at selection time.
    pub breakers: Vec<Breaker>,
}

/// Move candidates that an open breaker (or a half-open one with no trial
/// left) guards into the exclusions. Filtering, not fallback: nothing was sent.
pub(crate) fn apply_breakers(
    selection: &mut Selection,
    breakers: &[Breaker],
    now: DateTime<Utc>,
    cfg: &super::BreakerConfig,
) {
    let candidates = std::mem::take(&mut selection.candidates);
    for c in candidates {
        let blocking = breakers
            .iter()
            .filter(|b| b.covers(c.account_id, c.provider, &c.model_id) && !b.admits(now, cfg))
            // Report the one that lasts longest (owner-only first).
            .max_by_key(|b| (b.needs_owner, b.until));
        match blocking {
            Some(b) => selection.exclusions.push(circuit_exclusion(&c, b)),
            None => selection.candidates.push(c),
        }
    }
}

fn circuit_exclusion(c: &Candidate, b: &Breaker) -> Exclusion {
    Exclusion {
        account_id: c.account_id,
        model_id: c.model_id.clone(),
        account_name: c.account_name.clone(),
        reason: ExclusionReason::CircuitOpen {
            scope: b.scope,
            until: b.until,
            cause: b.reason,
            needs_owner: b.needs_owner,
        },
    }
}

/// The option for an employee's next turn and the fallback state it implies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackDecision {
    pub choice: Choice,
    /// `Some` while the employee is off its preferred option. When `choice`
    /// is the preferred step again, the state stays until a real request to
    /// it succeeds ([`Router::record_success`]): recovery is confirmed by
    /// work, never by a synthetic probe.
    pub state: Option<FallbackState>,
}

impl Router {
    /// Every fallback candidate for an employee passes this filter first
    /// (default: allow all). See [`crate::fallback::CandidateFilter`].
    pub fn with_candidate_filter(mut self, filter: Arc<dyn CandidateFilter>) -> Self {
        self.filter = filter;
        self
    }

    /// Price and free-tier facts beyond the gateway registry, for cost-aware
    /// fallback ordering. See [`crate::fallback::CostCatalog`].
    pub fn with_cost_catalog(mut self, catalog: Arc<dyn CostCatalog>) -> Self {
        self.cost_catalog = Some(catalog);
        self
    }

    pub(crate) fn breaker_store(&self) -> &BreakerStore {
        &self.breakers
    }

    pub(crate) fn state_store(&self) -> &StateStore {
        &self.states
    }

    pub(crate) fn settings(&self) -> &aai_storage::Settings {
        &self.settings
    }

    pub(crate) fn candidate_filter(&self) -> &dyn CandidateFilter {
        &*self.filter
    }

    pub(crate) fn cost_catalog(&self) -> Option<&dyn CostCatalog> {
        self.cost_catalog.as_deref()
    }

    /// The owner's global default chain (empty when none is set).
    pub async fn default_fallback_chain(&self) -> Result<FallbackChain, RouterError> {
        Ok(self
            .settings()
            .get::<FallbackChain>(DEFAULT_CHAIN_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_default_fallback_chain(
        &self,
        chain: &FallbackChain,
    ) -> Result<(), RouterError> {
        Ok(self.settings().set(DEFAULT_CHAIN_KEY, chain).await?)
    }

    /// The chain to use: an externally supplied one (per employee, e.g. from
    /// a staffing policy) when it has steps, else the owner's global default.
    pub async fn effective_chain(
        &self,
        supplied: Option<&FallbackChain>,
    ) -> Result<FallbackChain, RouterError> {
        match supplied {
            Some(chain) if !chain.entries.is_empty() => Ok(chain.clone()),
            _ => self.default_fallback_chain().await,
        }
    }

    /// Pick the option for `employee`'s next turn from `chain` (see
    /// [`Router::effective_chain`]).
    ///
    /// Walks the chain in order, rotating to another eligible account of the
    /// same provider with the same model before moving to the next step; then
    /// any other cloud option; then a local model. Every option passes the
    /// candidate filter first. The preferred step is always tried first, so
    /// the employee returns to it by itself once its breakers half-open.
    /// `exclude` lists options that already failed for the current work; the
    /// runtime's handover keeps the progress, this only decides who continues.
    ///
    /// Errors: [`RouterError::OptionsExhausted`] lists every option and why it
    /// is out; [`RouterError::NoEligibleOption`] means the filter refused all
    /// usable options and the run must wait for the owner.
    pub async fn choose_for_employee(
        &self,
        employee: EmployeeId,
        chain: &FallbackChain,
        request: &RoutingRequest,
        exclude: &[ModelRef],
    ) -> Result<FallbackDecision, RouterError> {
        let (choice, providers) = self
            .plan_choice(employee, chain, request, exclude, &Limits::default())
            .await?;
        let now = self.now();

        let preferred = chain.preferred().map(|e| e.target.resolved(&providers));
        let states = self.state_store();
        let state = match preferred {
            None => {
                states.end_unless(employee, |_| false).await?;
                None
            }
            Some(preferred) if !choice.on_fallback(chain) => {
                // Back on the preferred step: keep the record until it delivers.
                states
                    .end_unless(employee, |s| s.preferred == preferred)
                    .await?;
                states.get(employee).await?
            }
            Some(preferred) => {
                let current = choice.candidate.model_ref();
                let reason = choice
                    .preferred_unavailable
                    .clone()
                    .unwrap_or_else(|| "the preferred option is unavailable".into());
                match states
                    .note_fallback(employee, &preferred, &current, &reason, now)
                    .await?
                {
                    StateChange::Entered(state) => {
                        self.publish_switch(&state, None, "entered");
                        Some(state)
                    }
                    StateChange::Continued { state, previous } => {
                        if previous != state.current {
                            self.publish_switch(&state, Some(&previous), "switched");
                        }
                        Some(state)
                    }
                }
            }
        };
        Ok(FallbackDecision { choice, state })
    }

    /// The choice itself, half-open trials claimed, without touching the
    /// employee's fallback state.
    pub(super) async fn plan_choice(
        &self,
        employee: EmployeeId,
        chain: &FallbackChain,
        request: &RoutingRequest,
        exclude: &[ModelRef],
        limits: &Limits<'_>,
    ) -> Result<(Choice, HashMap<AccountId, ProviderKind>), RouterError> {
        let mut request = request.clone();
        let accounts = self.gateway().accounts().await?;
        request
            .preferences
            .named_accounts
            .extend(accounts.iter().filter(|a| chain.names(a)).map(|a| a.id));
        let routed = self.routed_selection(&request, false).await?;
        let mut candidates = routed.selection.candidates;
        let mut exclusions = routed.selection.exclusions;
        limits.apply(&mut candidates, &mut exclusions, &|c| {
            cost_class(c, self.cost_catalog())
        });
        let mut refused: HashMap<ModelRef, Vec<String>> = HashMap::new();
        for c in &candidates {
            if exclude.contains(&c.model_ref()) {
                continue;
            }
            match self.candidate_filter().check(employee, c).await {
                Ok(Eligibility::Eligible) => {}
                Ok(Eligibility::NotEligible { reasons }) => {
                    refused.insert(c.model_ref(), reasons);
                }
                Err(e) => {
                    return Err(RouterError::InvalidPolicy(format!(
                        "the candidate filter could not decide on {} (\"{}\"): {e}",
                        c.model_id, c.account_name
                    )));
                }
            }
        }
        let catalog = self.cost_catalog();
        let cost = |c: &Candidate| cost_class(c, catalog);
        let now = self.now();
        // Bounded: each pass removes one candidate whose half-open trial was taken.
        let choice = loop {
            let input = PlanInput {
                chain,
                candidates: &candidates,
                exclusions: &exclusions,
                providers: &routed.providers,
                exclude,
                refused: &refused,
                cost: &cost,
            };
            let choice = match plan::choose(&input) {
                Ok(choice) => choice,
                Err(PlanError::Exhausted(e)) => return Err(e.into()),
                Err(PlanError::NoEligible(e)) => return Err(e.into()),
            };
            match self
                .claim_trials(&choice.candidate, &routed.breakers, now)
                .await?
            {
                None => break choice,
                Some(busy) => {
                    exclusions.push(circuit_exclusion(&choice.candidate, &busy));
                    candidates.retain(|c| c.model_ref() != choice.candidate.model_ref());
                }
            }
        };
        Ok((choice, routed.providers))
    }

    /// Whether `employee` is off its preferred option, since when and why.
    pub async fn fallback_status(
        &self,
        employee: EmployeeId,
    ) -> Result<Option<FallbackState>, RouterError> {
        Ok(self.state_store().get(employee).await?)
    }

    /// Take the half-open trials guarding `candidate`. Returns the breaker
    /// that had no trial left, or `None` when the candidate may be sent.
    pub(crate) async fn claim_trials(
        &self,
        candidate: &Candidate,
        breakers: &[Breaker],
        now: DateTime<Utc>,
    ) -> Result<Option<Breaker>, RouterError> {
        let cfg = &self.config().breaker;
        for b in breakers.iter().filter(|b| {
            b.covers(
                candidate.account_id,
                candidate.provider,
                &candidate.model_id,
            ) && b.phase(now) == BreakerPhase::HalfOpen
        }) {
            let key = Breaker::key(
                b.scope,
                candidate.account_id,
                candidate.provider,
                &candidate.model_id,
            );
            if !self
                .breaker_store()
                .claim_trial(b.scope, &key, now, cfg)
                .await?
            {
                return Ok(Some(b.clone()));
            }
        }
        Ok(None)
    }

    /// The breakers, brought in line with the accounts' health first. The
    /// gateway decides whether an account works: when a request to it (a
    /// connection test, a chat) succeeded after its breaker opened and nothing
    /// failed since, the breaker is out of date. An account whose failure the
    /// gateway did not see says nothing here.
    pub(crate) async fn current_breakers(
        &self,
        accounts: &[ProviderAccount],
    ) -> Result<Vec<Breaker>, RouterError> {
        let rows = self.breaker_store().all().await?;
        let mut changed = false;
        for b in &rows {
            let worked = accounts
                .iter()
                .filter(|a| b.account_id == Some(a.id) && a.health.status == HealthStatus::Healthy)
                .filter_map(|a| {
                    let at = a.health.last_success_at?;
                    a.health.last_error_at.is_some_and(|e| e < at).then_some(at)
                })
                .any(|at| at > b.updated_at);
            if worked && b.after_account_success() != AfterSuccess::Keep {
                self.breaker_store()
                    .account_succeeded(b, self.now())
                    .await?;
                changed = true;
            }
        }
        if changed {
            return Ok(self.breaker_store().all().await?);
        }
        Ok(rows)
    }

    /// Snapshot, select, then apply circuit breakers.
    pub(crate) async fn routed_selection(
        &self,
        request: &RoutingRequest,
        streaming: bool,
    ) -> Result<RoutedSelection, RouterError> {
        let snapshot = self.snapshot(&request.normalized_task_kind()).await?;
        let breakers = self.current_breakers(&snapshot.accounts).await?;
        let mut selection = crate::selection::select_candidates(
            request,
            streaming,
            &snapshot,
            &self.config().selection,
        );
        apply_breakers(
            &mut selection,
            &breakers,
            snapshot.now,
            &self.config().breaker,
        );
        let providers = snapshot
            .accounts
            .iter()
            .map(|a| (a.id, a.provider))
            .collect();
        Ok(RoutedSelection {
            selection,
            providers,
            breakers,
        })
    }
}
