//! The budget gate in front of every model call an agent run makes.
//!
//! `BudgetedModels` wraps any [`ModelClient`] (normally [`crate::RoutedModels`])
//! and asks `aai-budget` before each `call`:
//!
//! - `Allow`: the call goes ahead.
//! - `Warn`: the call goes ahead; a newly opened warning incident is published
//!   as `BudgetWarning`.
//! - `Block`: the model is **not** called. The run gets a `NoRoute` failure with
//!   code [`BUDGET_BLOCKED`] and `retry_after` set to when the period resets,
//!   so the runtime parks it in `WaitingForResources` instead of switching to
//!   another model (every model is under the same cap). A newly opened incident
//!   is published as `BudgetBlocked`, and so is a task's spend check-in, once,
//!   when the task asks.
//!
//! Everything an agent run does is unattended (`Origin::Unattended`): the owner's
//! own chat does not go through the runtime. A failed check fails closed: the
//! call is not made and the run waits [`CHECK_RETRY`] before trying again.
//!
//! The cost estimate uses the model's registered price: prompt estimate at the
//! input price plus the output reserve at the output price, as the router does.
//! A model with no known price gives an unpriced estimate, which `aai-budget`
//! blocks under a money cap unless the company allows unpriced usage.

use aai_budget::{BlockReason, BudgetGate, Decision, Estimate, IncidentRef, Metric, Origin};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, Gateway, ModelInfo, ProviderKind, effort,
};
use aai_runtime::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use async_trait::async_trait;
use serde_json::json;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

/// `ModelFailure::code` of a call the budget gate refused.
pub const BUDGET_BLOCKED: &str = "budget_blocked";
/// `ModelFailure::code` when the budget could not be checked (fails closed).
pub const BUDGET_CHECK_FAILED: &str = "budget_check_failed";
/// `ModelFailure::code` of a call a [`CallLimit`] refused. The run waits until
/// someone changes the limit and continues it.
pub const CALL_LIMITED: &str = "call_limited";
/// `ModelFailure::code` when a token limit applies and the account cannot be
/// held to the output limit that would be counted (a ChatGPT plan takes
/// none), so the tokens of the call cannot be bounded before it is made.
pub const NO_TOKEN_LIMIT_SENT: &str = "no_token_limit_sent";
/// The reason given with [`NO_TOKEN_LIMIT_SENT`].
const NO_TOKEN_LIMIT_SENT_REASON: &str = "a token limit applies, and this AI account cannot be \
     held to a number of output tokens, so it was not called under that limit";
/// How long a run waits after a failed budget check before trying again.
pub const CHECK_RETRY: Duration = Duration::from_secs(60);
/// Output reserve when the request sets no `max_tokens` (the router's default).
const DEFAULT_OUTPUT_RESERVE: u32 = aai_router::request::DEFAULT_RESERVED_OUTPUT_TOKENS;

/// A further limit on the model calls of particular work (an owner's "own
/// this result" job), asked before the budget gate.
#[async_trait]
pub trait CallLimit: Send + Sync {
    /// Why this call may not be made, or `None` when it may. An error means
    /// the limit could not be checked: the call is not made.
    async fn refuse(
        &self,
        ctx: &CallContext,
        estimate: &Estimate,
    ) -> Result<Option<String>, String>;
}

/// What the checks decided for one call.
enum Decided {
    /// No cap can apply: neither the employee nor the task has a company.
    NoCompany,
    /// Refused by the [`CallLimit`].
    Limited(String),
    /// A token limit applies and the account sends no output limit.
    Unbounded,
    /// Checked by the budget gate.
    Checked(Box<Checked>),
}

/// A call the budget gate checked.
struct Checked {
    company: CompanyId,
    decision: Decision,
    /// The request with the output limit that was counted, when a cap
    /// applies and the request set none.
    capped: Option<ChatRequest>,
}

#[derive(Clone)]
pub struct BudgetedModels {
    inner: Arc<dyn ModelClient>,
    gate: BudgetGate,
    gateway: Gateway,
    pool: sqlx::SqlitePool,
    bus: Option<EventBus>,
    limit: Option<Arc<dyn CallLimit>>,
}

impl BudgetedModels {
    pub fn new(
        inner: Arc<dyn ModelClient>,
        gate: BudgetGate,
        gateway: Gateway,
        db: &aai_storage::Db,
    ) -> Self {
        Self {
            inner,
            gate,
            gateway,
            pool: db.pool().clone(),
            bus: None,
            limit: None,
        }
    }

    /// Also ask `limit` before each call. It can only refuse: the budget
    /// gate still decides every call it lets through.
    pub fn with_call_limit(mut self, limit: Arc<dyn CallLimit>) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Publish `BudgetWarning` / `BudgetBlocked` for newly opened incidents.
    pub fn with_events(mut self, bus: EventBus) -> Self {
        self.bus = Some(bus);
        self
    }

    /// The company a call is charged to: the employee's, else the task's.
    /// `None` when neither is known (no cap can apply).
    async fn company_of(&self, ctx: &CallContext) -> Result<Option<CompanyId>, String> {
        if let Some(e) = ctx.employee_id
            && let Some(c) = self.lookup("employees", &e.to_string()).await?
        {
            return Ok(Some(c));
        }
        if let Some(t) = ctx.task_id {
            return self.lookup("tasks", &t.to_string()).await;
        }
        Ok(None)
    }

    async fn lookup(&self, table: &str, id: &str) -> Result<Option<CompanyId>, String> {
        let sql = match table {
            "employees" => "SELECT company_id FROM employees WHERE id = ?",
            _ => "SELECT company_id FROM tasks WHERE id = ?",
        };
        let row: Option<(Option<String>,)> = sqlx::query_as(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        match row.and_then(|(c,)| c) {
            None => Ok(None),
            Some(c) => CompanyId::from_str(&c)
                .map(Some)
                .map_err(|e| format!("bad company id {c}: {e:?}")),
        }
    }

    /// The model's registered info, if any.
    async fn info(&self, model: &ModelRef) -> Result<Option<ModelInfo>, String> {
        Ok(self
            .gateway
            .models(Some(model.account_id))
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|m| m.info.model_id == model.model_id)
            .map(|m| m.info))
    }

    /// What the caps of `company` that apply to a call for `employee` (the
    /// company's own caps, and that employee's) count.
    async fn capped(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
    ) -> Result<Vec<Metric>, String> {
        Ok(self
            .gate
            .caps(company)
            .await
            .map_err(|e| e.to_string())?
            .iter()
            .filter(|c| c.scope.employee.is_none() || c.scope.employee == employee)
            .map(|c| c.limit.metric())
            .collect())
    }

    /// The provider of the account `model` is on.
    async fn kind(&self, model: &ModelRef) -> Result<ProviderKind, String> {
        Ok(self
            .gateway
            .account(model.account_id)
            .await
            .map_err(|e| e.to_string())?
            .provider)
    }

    fn estimate(
        kind: ProviderKind,
        info: Option<&ModelInfo>,
        req: &ChatRequest,
    ) -> Result<Estimate, String> {
        let input = req.estimate_tokens();
        // What the account's adapter really sends as the limit, or what a
        // thinking level allows when it sends none.
        let output = effort::counted_output(kind, req, DEFAULT_OUTPUT_RESERVE);
        let pricing = info.and_then(|i| i.pricing.as_ref());
        let cost = pricing.map(|p| {
            (f64::from(input) * p.input_per_mtok + f64::from(output) * p.output_per_mtok)
                / 1_000_000.0
        });
        Estimate::from_usd(cost, u64::from(input) + u64::from(output)).map_err(|e| e.to_string())
    }

    async fn decide(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<Decided, String> {
        let Some(company) = self.company_of(ctx).await? else {
            return Ok(Decided::NoCompany);
        };
        // An employee from another company (or one deleted since) is not
        // passed on: the task's company is charged at company scope.
        let employee = match ctx.employee_id {
            Some(e) if self.lookup("employees", &e.to_string()).await? == Some(company) => Some(e),
            _ => None,
        };
        let info = self.info(model).await?;
        // Under a cap the request is sent the output limit that is counted,
        // so the estimate is a ceiling. With no cap it is left as it is.
        let metrics = self.capped(company, employee).await?;
        let capped = if metrics.is_empty() {
            None
        } else {
            effort::with_capped_output(req, info.as_ref().and_then(|i| i.max_output_tokens))
        };
        let kind = self.kind(model).await?;
        let sent = capped.as_ref().unwrap_or(req);
        if unbounded(kind, sent, &metrics) {
            return Ok(Decided::Unbounded);
        }
        let estimate = Self::estimate(kind, info.as_ref(), sent)?;
        if let Some(limit) = &self.limit
            && let Some(reason) = limit.refuse(ctx, &estimate).await?
        {
            return Ok(Decided::Limited(reason));
        }
        let decision = self
            .gate
            .check_task(company, employee, ctx.task_id, Origin::Unattended, estimate)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Decided::Checked(Box::new(Checked {
            company,
            decision,
            capped,
        })))
    }

    fn publish(
        &self,
        kind: EventKind,
        summary: String,
        company: CompanyId,
        ctx: &CallContext,
        incidents: &[IncidentRef],
    ) {
        let new: Vec<String> = incidents
            .iter()
            .filter(|i| i.newly_opened)
            .map(|i| i.id.to_string())
            .collect();
        if !new.is_empty() {
            self.send(kind, summary, company, ctx, &new);
        }
    }

    fn send(
        &self,
        kind: EventKind,
        summary: String,
        company: CompanyId,
        ctx: &CallContext,
        incident_ids: &[String],
    ) {
        let Some(bus) = &self.bus else { return };
        bus.publish(Event::new(
            kind,
            summary,
            json!({
                "company_id": company.to_string(),
                "employee_id": ctx.employee_id.map(|e: EmployeeId| e.to_string()),
                "task_id": ctx.task_id.map(|t: TaskId| t.to_string()),
                "incident_ids": incident_ids,
            }),
        ));
    }
}

#[async_trait]
impl ModelClient for BudgetedModels {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        self.inner.select(needs, estimated_tokens, exclude).await
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let checked = match self.decide(model, req, ctx).await {
            Err(e) => {
                tracing::error!(error = %e, "budget check failed; model call not made");
                return Err(ModelFailure::new(
                    FailureKind::NoRoute,
                    BUDGET_CHECK_FAILED,
                    format!("the budget could not be checked, so no model was called: {e}"),
                )
                .with_retry_after(Some(CHECK_RETRY)));
            }
            Ok(checked) => checked,
        };
        let Checked {
            company,
            decision,
            capped,
        } = match checked {
            Decided::NoCompany => return self.inner.call(model, req, ctx).await,
            Decided::Limited(reason) => {
                return Err(ModelFailure::new(
                    FailureKind::NoRoute,
                    CALL_LIMITED,
                    reason,
                ));
            }
            Decided::Unbounded => {
                return Err(ModelFailure::new(
                    FailureKind::NoRoute,
                    NO_TOKEN_LIMIT_SENT,
                    NO_TOKEN_LIMIT_SENT_REASON,
                ));
            }
            Decided::Checked(c) => *c,
        };
        self.act_on(company, decision, ctx)?;
        self.inner
            .call(model, capped.as_ref().unwrap_or(req), ctx)
            .await
    }
}

impl BudgetedModels {
    /// Publish what the gate decided; a block is returned as the failure.
    fn act_on(
        &self,
        company: CompanyId,
        decision: Decision,
        ctx: &CallContext,
    ) -> Result<(), ModelFailure> {
        match decision {
            Decision::Allow => {}
            Decision::Warn { pct, incidents, .. } => {
                self.publish(
                    EventKind::BudgetWarning,
                    format!("A budget is {pct}% used"),
                    company,
                    ctx,
                    &incidents,
                );
            }
            Decision::Block {
                reason,
                resumes_at,
                incidents,
            } => {
                let message = reason.message();
                if let BlockReason::SpendCheckIn { newly_asked, .. } = &reason {
                    if *newly_asked {
                        self.send(
                            EventKind::BudgetBlocked,
                            format!("A task waits for your answer: {message}"),
                            company,
                            ctx,
                            &[],
                        );
                    }
                } else {
                    self.publish(
                        EventKind::BudgetBlocked,
                        format!("Work paused by a budget: {message}"),
                        company,
                        ctx,
                        &incidents,
                    );
                }
                let wait = resumes_at
                    .and_then(|t| (t - aai_core::now()).to_std().ok())
                    .filter(|d| !d.is_zero());
                return Err(
                    ModelFailure::new(FailureKind::NoRoute, BUDGET_BLOCKED, message)
                        .with_retry_after(wait),
                );
            }
        }
        Ok(())
    }
}

/// Whether a call under these caps cannot be bounded in tokens beforehand: a
/// token limit applies, and the account sends no output limit for `req`, so
/// the answer's length is not held to anything that could be counted.
fn unbounded(kind: ProviderKind, req: &ChatRequest, metrics: &[Metric]) -> bool {
    metrics.contains(&Metric::Tokens) && effort::sent_output_limit(kind, req).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_not_called_under_a_token_limit() {
        let capped = effort::with_capped_output(&ChatRequest::default(), None).unwrap();
        let plan = ProviderKind::ChatGptPlan;
        assert!(unbounded(plan, &capped, &[Metric::Tokens]));
        assert!(unbounded(plan, &capped, &[Metric::Money, Metric::Tokens]));
        // A money limit alone, or no limit, does not refuse it here.
        assert!(!unbounded(plan, &capped, &[Metric::Money]));
        assert!(!unbounded(plan, &capped, &[]));
        // Accounts that send the counted limit are called.
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Mock,
        ] {
            assert!(!unbounded(kind, &capped, &[Metric::Tokens]), "{kind:?}");
        }
    }
}
