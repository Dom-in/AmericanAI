//! Reporting outcomes back to the router: failures open breakers, successes
//! close them and end an employee's fallback; every switch is an event.

use super::breaker::{Breaker, BreakerPhase, provider_name};
use super::chain::ChainTarget;
use super::failure::{FailureKind, FailureReport};
use super::state_store::FallbackState;
use crate::error::RouterError;
use crate::request::ModelRef;
use crate::router::{Router, random_unit};
use crate::selection::Candidate;
use aai_core::id::{AccountId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_gateway::GatewayError;
use serde_json::json;

impl Router {
    /// Report a failed provider call made outside [`Router::chat`] (the
    /// employee runtime calls the gateway itself). Counts it against the
    /// model's, account's and provider's breakers as its kind dictates (see
    /// [`super::breaker`]) and returns the rows written. Empty when the kind
    /// says nothing about availability, or the account no longer exists.
    pub async fn record_failure(
        &self,
        model: &ModelRef,
        failure: &FailureReport,
    ) -> Result<Vec<Breaker>, RouterError> {
        let account = match self.gateway().account(model.account_id).await {
            Ok(a) => a,
            Err(GatewayError::AccountNotFound(_)) => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let rows = self
            .breaker_store()
            .record_failure(
                model.account_id,
                account.provider,
                &model.model_id,
                failure,
                self.now(),
                &self.config().breaker,
                random_unit(),
            )
            .await?;
        self.tell_owner(&account.display_name, model.account_id, failure, &rows);
        Ok(rows)
    }

    /// Report a successful provider call. Closes the model's, account's and
    /// provider's breakers and, when it served `employee`'s preferred option,
    /// ends the fallback: returns the state that ended.
    pub async fn record_success(
        &self,
        employee: Option<EmployeeId>,
        model: &ModelRef,
    ) -> Result<Option<FallbackState>, RouterError> {
        let provider = match self.gateway().account(model.account_id).await {
            Ok(a) => Some(a.provider),
            Err(GatewayError::AccountNotFound(_)) => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(p) = provider {
            self.breaker_store()
                .record_success(model.account_id, p, &model.model_id)
                .await?;
        }
        let Some(employee) = employee else {
            return Ok(None);
        };
        let serves = |preferred: &ChainTarget| match provider {
            Some(p) => preferred.matches(model.account_id, p, &model.model_id),
            None => {
                preferred.account_id == Some(model.account_id)
                    && preferred
                        .model_id
                        .as_deref()
                        .is_none_or(|m| m == model.model_id)
            }
        };
        let ended = self
            .state_store()
            .end_unless(employee, |s| !serves(&s.preferred))
            .await?;
        if let Some(state) = &ended {
            let back = FallbackState {
                current: model.clone(),
                ..state.clone()
            };
            self.publish_switch(&back, Some(&state.current), "recovered");
        }
        Ok(ended)
    }

    /// Every breaker that is not closed (open or half-open), for the UI.
    pub async fn breakers(&self) -> Result<Vec<Breaker>, RouterError> {
        let now = self.now();
        let mut rows = self
            .current_breakers(&self.gateway().accounts().await?)
            .await?;
        rows.retain(|b| b.phase(now) != BreakerPhase::Closed);
        Ok(rows)
    }

    /// Forget an account's breakers after the owner acted (saved a new key,
    /// topped up credit). Pair with `Gateway::reset_health`.
    pub async fn clear_account_breakers(&self, account: AccountId) -> Result<(), RouterError> {
        Ok(self.breaker_store().clear_account(account).await?)
    }

    /// The owner changed the account's key or address. Not taken as healthy:
    /// one real request is let through, and its answer closes the breaker or
    /// opens it again.
    pub async fn retry_account(&self, account: AccountId) -> Result<(), RouterError> {
        Ok(self
            .breaker_store()
            .half_open_account(account, self.now())
            .await?)
    }

    /// Accounts and models that open breakers keep from getting work now, as
    /// stable keys. Changes when a breaker closes or lets a trial through.
    pub async fn blocked_now(&self) -> Result<Vec<String>, RouterError> {
        let now = self.now();
        let cfg = &self.config().breaker;
        let rows = self
            .current_breakers(&self.gateway().accounts().await?)
            .await?;
        Ok(rows
            .iter()
            .filter(|b| !b.admits(now, cfg))
            .map(|b| {
                let who = b.account_id.map(|a| a.to_string());
                format!(
                    "{}:{}:{}",
                    b.scope.as_str(),
                    who.unwrap_or_else(|| provider_name(b.provider)),
                    b.model_id.as_deref().unwrap_or_default()
                )
            })
            .collect())
    }

    /// [`Router::record_failure`] for the router's own loop: a storage failure
    /// must not stop the next candidate from being tried, so it is logged.
    pub(crate) async fn note_failure(&self, candidate: &Candidate, failure: &FailureReport) {
        let result = self
            .breaker_store()
            .record_failure(
                candidate.account_id,
                candidate.provider,
                &candidate.model_id,
                failure,
                self.now(),
                &self.config().breaker,
                random_unit(),
            )
            .await;
        match result {
            Ok(rows) => self.tell_owner(
                &candidate.account_name,
                candidate.account_id,
                failure,
                &rows,
            ),
            Err(e) => {
                tracing::error!(account = %candidate.account_id, model = %candidate.model_id, error = %e, "failed to record a circuit breaker failure")
            }
        }
    }

    /// Close breakers after a success in the router's own loop. Logged, not
    /// returned: the response is already paid for and must reach the caller.
    pub(crate) async fn note_success(&self, candidate: &Candidate, breakers: &[Breaker]) {
        if !breakers.iter().any(|b| {
            b.covers(
                candidate.account_id,
                candidate.provider,
                &candidate.model_id,
            )
        }) {
            return;
        }
        if let Err(e) = self
            .breaker_store()
            .record_success(
                candidate.account_id,
                candidate.provider,
                &candidate.model_id,
            )
            .await
        {
            tracing::error!(account = %candidate.account_id, model = %candidate.model_id, error = %e, "failed to close a circuit breaker");
        }
    }

    /// Rejected credentials and usage limits need the owner: say so once,
    /// when the account's breaker opens for them.
    fn tell_owner(
        &self,
        name: &str,
        account: AccountId,
        failure: &FailureReport,
        rows: &[Breaker],
    ) {
        let opened = rows
            .iter()
            .find(|b| b.scope == super::BreakerScope::Account && b.tripped && b.failures == 1);
        let Some(b) = opened else { return };
        let summary = match failure.kind {
            FailureKind::Auth => format!(
                "Account \"{name}\" needs attention: its credentials were rejected. It will not be used until you save a new key."
            ),
            FailureKind::UsageLimit => format!(
                "Account \"{name}\" reached a usage or credit limit. It rests until {} UTC or until you top it up.",
                b.until.map_or_else(
                    || "you act".into(),
                    |u| u.format("%Y-%m-%d %H:%M").to_string()
                )
            ),
            _ => return,
        };
        self.bus().publish(Event::new(
            EventKind::AccountHealthChanged,
            summary,
            json!({
                "account_id": account,
                "status": "unavailable",
                "error_kind": failure.kind.as_str(),
                "needs_owner": b.needs_owner,
                "unavailable_until": b.until,
                "source": "router_breaker",
            }),
        ));
    }

    /// "Switched from X to Y because Z", for the UI and analytics. `phase`
    /// is `entered`, `switched` or `recovered`.
    pub(crate) fn publish_switch(
        &self,
        state: &FallbackState,
        previous: Option<&ModelRef>,
        phase: &str,
    ) {
        let side = |m: &ModelRef| json!({"account_id": m.account_id, "model": m.model_id});
        let preferred = json!({
            "account_id": state.preferred.account_id,
            "model": state.preferred.model_id,
            "provider": state.preferred.provider.map(super::breaker::provider_name),
        });
        let from = previous.map_or_else(|| preferred.clone(), side);
        let from_label = previous.map_or_else(|| state.preferred.label(), |m| m.model_id.clone());
        let summary = match phase {
            "recovered" => format!(
                "Switched back from {from_label} to the preferred {} (on fallback since {} UTC)",
                state.preferred.label(),
                state.since.format("%Y-%m-%d %H:%M")
            ),
            _ => format!(
                "Switched from {from_label} to {} because {}",
                state.current.model_id, state.reason
            ),
        };
        self.bus().publish(Event::new(
            EventKind::ModelFallback,
            summary,
            json!({
                "phase": phase,
                "automatic": true,
                "employee_id": state.employee_id,
                "from": from,
                "to": side(&state.current),
                "preferred": preferred,
                "reason": state.reason,
                "since": state.since,
            }),
        ));
    }
}
