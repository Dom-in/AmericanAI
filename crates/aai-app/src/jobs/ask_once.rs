//! One request to exactly the model a person picked, for them, before anyone
//! is hired: writing a job draft, or checking tool use.
//!
//! It is sent once, never retried and never to another model instead. Before
//! it the emergency stop, the company's Stop and pauses, the connection and
//! the spending limits are checked; unlike the owner's chat, neither use is
//! worth going over a limit for. The gateway records its use and cost.

use super::hire::HireModelRef;
use crate::AppCore;
use aai_budget::{Decision, Estimate, Origin};
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{CallContext, ChatRequest, ChatResponse};
use aai_org::{PauseScope, RoleKind};
use aai_staffing::ConnectionKind;
use serde::{Deserialize, Serialize};

/// Why the picked model gave no usable answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiSkip {
    EmergencyStop,
    /// The company's work is stopped or paused.
    Paused,
    /// That model is not ready on that connection.
    NotReady,
    SpendingLimit,
    /// The company has a spending limit but no boss its use could be counted
    /// to, so the limit could not hold.
    NoBoss,
    /// The request was sent and failed.
    Failed,
    /// The model answered, but not with what was asked for, or was cut short.
    Unusable,
}

/// Why no answer came back: reason, detail, request sent.
pub(super) struct Skipped(
    pub(super) AiSkip,
    pub(super) Option<String>,
    pub(super) bool,
);

impl Skipped {
    fn before(why: AiSkip, detail: Option<String>) -> Self {
        Self(why, detail, false)
    }
}

impl AppCore {
    /// The model's answer to `request`, or why there is none. `plans`: also
    /// through an account the owner signed in to with their own plan; only
    /// for a request the owner clicked for. Such a request is the owner's
    /// own, never an employee's.
    pub(super) async fn ask_once(
        &self,
        company: CompanyId,
        model: &HireModelRef,
        request: &ChatRequest,
        purpose: &str,
        plans: bool,
    ) -> CoreResult<Result<ChatResponse, Skipped>> {
        // Taken before the check, so a stop in between still cancels it.
        let stopped = self.cancellation.app_token();
        if self.is_stopped() {
            return Ok(Err(Skipped::before(AiSkip::EmergencyStop, None)));
        }
        let boss = self.company_boss(company).await?;
        if self.company_work_paused(company).await? {
            return Ok(Err(Skipped::before(AiSkip::Paused, None)));
        }
        let pause = match boss {
            Some(b) => self.org.is_paused(b).await?.map(|p| p.reason),
            None => self
                .org
                .active_pause(PauseScope::Company(company))
                .await?
                .map(|p| p.reason),
        };
        if let Some(reason) = pause {
            return Ok(Err(Skipped::before(AiSkip::Paused, Some(reason))));
        }
        let found = self.connected_pool().await?.ready().find_map(|e| {
            (e.connection_id == model.account_id && e.facts.key.model_id == model.model_id)
                .then_some(e.kind)
        });
        let plan = match found {
            Some(ConnectionKind::Subscription) if !plans => None,
            Some(kind) => Some(kind == ConnectionKind::Subscription),
            None => None,
        };
        let Some(plan) = plan else {
            return Ok(Err(Skipped::before(AiSkip::NotReady, None)));
        };
        if let Some(skip) = self.over_limit(company, boss, model, request).await? {
            return Ok(Err(skip));
        }
        let ctx = CallContext {
            employee_id: if plan { None } else { boss },
            purpose: Some(purpose.into()),
            by_owner: plan.then_some(true),
            ..Default::default()
        };
        tokio::select! {
            biased;
            () = stopped.cancelled() => {
                Ok(Err(Skipped(AiSkip::EmergencyStop, None, true)))
            }
            reply = self.gateway.chat(model.account_id, request, &ctx) => Ok(
                reply.map_err(|e| Skipped(AiSkip::Failed, Some(e.to_string()), true))
            ),
        }
    }

    /// The company's working CEO, to whom planning costs are counted too.
    async fn company_boss(&self, company: CompanyId) -> CoreResult<Option<EmployeeId>> {
        Ok(self
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .find(|e| {
                e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
            })
            .map(|e| e.id))
    }

    async fn over_limit(
        &self,
        company: CompanyId,
        boss: Option<EmployeeId>,
        model: &HireModelRef,
        request: &ChatRequest,
    ) -> CoreResult<Option<Skipped>> {
        let limits = self.budget.status(company, boss).await?;
        if limits.is_empty() {
            return Ok(None);
        }
        if boss.is_none() {
            return Ok(Some(Skipped::before(AiSkip::NoBoss, None)));
        }
        let (input, output) = (request.estimate_tokens(), request.max_tokens.unwrap_or(0));
        let cost = self
            .gateway
            .models(Some(model.account_id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model.model_id)
            .and_then(|m| m.info.pricing)
            .map(|p| {
                (f64::from(input) * p.input_per_mtok + f64::from(output) * p.output_per_mtok)
                    / 1_000_000.0
            });
        let estimate = Estimate::from_usd(cost, u64::from(input) + u64::from(output))?;
        // Asked as the owner's own request, so no "work was stopped" incident
        // is opened, but what would stop unattended work stops this as well.
        Ok(
            match self
                .budget
                .check(company, boss, Origin::Owner, estimate)
                .await?
            {
                Decision::Allow
                | Decision::Warn {
                    owner_exempt: false,
                    ..
                } => None,
                Decision::Warn { .. } => Some(Skipped::before(AiSkip::SpendingLimit, None)),
                Decision::Block { reason, .. } => Some(Skipped::before(
                    AiSkip::SpendingLimit,
                    Some(reason.message()),
                )),
            },
        )
    }
}
