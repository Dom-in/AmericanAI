//! A task's cost before it runs and its spend while it runs (FG-05).
//!
//! - [`CostPreview`]: the model the run would start on, that model's known
//!   price, and an estimated cost *range* with its basis: what finished
//!   tasks like this one used (fewest to most tokens), or, with no such
//!   history, one model call (the prompt estimate, output up to the router's
//!   reserve). With no known price the range is absent ("price unknown"):
//!   nothing is invented, and a model with a price is never called free.
//! - [`SpendMeter`]: what the task's requests have recorded so far (cache
//!   reads and writes included) next to every budget cap the gate checks
//!   for the task's company and assignee, with this period's use.
//!
//! Prices carry no separate cache rate, so cached prompt tokens are priced
//! at the full input price: the preview is an upper figure for cached work.

use crate::AppCore;
use aai_analytics::AnalyticsService;
use aai_analytics::task_cost::{TaskHistory, TaskSpend};
use aai_budget::{CapReading, WARN_PCT};
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::{ChatRequest, Message, Pricing, Usage};
use aai_runtime::{ModelClient, ModelNeeds};
use aai_tasks::{TaskCategory, suggest_kind};
use aai_workforce::{EmployeeDirectory, RoutedModels};
use serde::Serialize;

/// Finished tasks a preview learns from, newest first.
pub const HISTORY_TASKS: u32 = 20;
/// Output reserve of one call when the request sets none (the router's).
const OUTPUT_RESERVE: u32 = aai_router::request::DEFAULT_RESERVED_OUTPUT_TOKENS;

/// The model a run would start on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviewModel {
    pub account_id: AccountId,
    pub account_name: String,
    pub model_id: String,
    pub model_name: String,
}

/// Where the token figures of a preview come from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TokenBasis {
    /// Fewest to most tokens and requests recorded by finished tasks of the
    /// same company and category.
    PastTasks {
        tasks: u64,
        input_low: u64,
        input_high: u64,
        output_low: u64,
        output_high: u64,
        requests_low: u64,
        requests_high: u64,
    },
    /// No such task yet: one model call. The prompt is estimated from the
    /// task's text (about four characters a token); the output is anything
    /// from nothing up to the reserve.
    OneCall {
        input_tokens: u32,
        output_reserve: u32,
    },
}

impl TokenBasis {
    fn from_history(h: &TaskHistory) -> Self {
        // Samples are whole token counts, so the casts are exact.
        Self::PastTasks {
            tasks: h.tasks,
            input_low: h.input_tokens.min as u64,
            input_high: h.input_tokens.max as u64,
            output_low: h.output_tokens.min as u64,
            output_high: h.output_tokens.max as u64,
            requests_low: h.requests.min as u64,
            requests_high: h.requests.max as u64,
        }
    }

    /// (input, output) tokens at the low and the high end.
    fn bounds(&self) -> ((u64, u64), (u64, u64)) {
        match *self {
            Self::PastTasks {
                input_low,
                input_high,
                output_low,
                output_high,
                ..
            } => ((input_low, output_low), (input_high, output_high)),
            Self::OneCall {
                input_tokens,
                output_reserve,
            } => {
                let i = u64::from(input_tokens);
                ((i, 0), (i, u64::from(output_reserve)))
            }
        }
    }
}

/// An estimated cost range in US dollars.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CostRange {
    pub low_usd: f64,
    pub high_usd: f64,
}

/// What a task is expected to cost before it runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostPreview {
    /// `None` with `no_model` saying why (no assignee, no usable model).
    pub model: Option<PreviewModel>,
    pub no_model: Option<String>,
    /// The model's registered price; `None` is "price unknown".
    pub pricing: Option<Pricing>,
    pub basis: TokenBasis,
    /// `None` when there is no model or its price is unknown.
    pub cost: Option<CostRange>,
}

/// A task's recorded spend next to the caps that can stop it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpendMeter {
    pub spend: TaskSpend,
    /// Every cap the budget gate checks for the task's company and
    /// assignee, with this period's use (company-wide, not this task's).
    pub caps: Vec<CapReading>,
    /// The share of a cap at which the gate starts warning.
    pub warn_pct: u32,
}

/// The price of `basis` at `pricing`, low to high.
pub fn cost_range(pricing: &Pricing, basis: &TokenBasis) -> Option<CostRange> {
    let price = |(i, o): (u64, u64)| {
        pricing.cost(Usage {
            input_tokens: Some(u32::try_from(i).unwrap_or(u32::MAX)),
            output_tokens: Some(u32::try_from(o).unwrap_or(u32::MAX)),
            ..Default::default()
        })
    };
    let (low, high) = basis.bounds();
    Some(CostRange {
        low_usd: price(low)?,
        high_usd: price(high)?,
    })
}

/// Prompt estimate of a task's first call: the role instructions and the
/// task text, as the dispatcher sends them.
pub fn prompt_estimate(instructions: &str, objective: &str) -> u32 {
    ChatRequest {
        system: (!instructions.is_empty()).then(|| instructions.to_string()),
        messages: vec![Message::user(objective)],
        ..Default::default()
    }
    .estimate_tokens()
}

impl AppCore {
    /// The estimated cost of a task's run, with its basis. Reads only.
    pub async fn task_cost_preview(&self, task_id: TaskId) -> CoreResult<CostPreview> {
        let task = self.tasks.get_task(task_id).await?;
        let objective = aai_workforce::objective(&task);
        let analytics = AnalyticsService::new(self.db.clone());
        let history = analytics.similar_task_usage(task_id, HISTORY_TASKS).await?;
        self.cost_preview_for(
            task.assignee,
            &objective,
            task.spec.kind.clone(),
            history.as_ref(),
            None,
        )
        .await
    }

    /// The same estimate for a task that does not exist yet (a schedule the
    /// owner is about to confirm), from the company's finished tasks of the
    /// kind its title suggests, as when it is created. `model`: the one the
    /// owner chose for it, instead of the employee's usual one. Reads only.
    pub async fn new_task_cost_preview(
        &self,
        company: CompanyId,
        assignee: Option<EmployeeId>,
        title: &str,
        details: &str,
        model: Option<&aai_router::ModelRef>,
    ) -> CoreResult<CostPreview> {
        let kind = suggest_kind(title, None).map_or(TaskCategory::Other, |s| s.category);
        let history = AnalyticsService::new(self.db.clone())
            .category_usage(company, kind.as_str(), HISTORY_TASKS)
            .await?;
        let objective = format!("{title}\n\n{details}");
        self.cost_preview_for(assignee, &objective, None, history.as_ref(), model)
            .await
    }

    async fn cost_preview_for(
        &self,
        assignee: Option<EmployeeId>,
        objective: &str,
        task_kind: Option<String>,
        history: Option<&TaskHistory>,
        chosen: Option<&aai_router::ModelRef>,
    ) -> CoreResult<CostPreview> {
        let Some(assignee) = assignee else {
            let basis = basis_for(history, prompt_estimate("", objective));
            return Ok(no_model(
                basis,
                "Assign the task to see its model and cost.",
            ));
        };
        let profile = self
            .staff
            .profile(assignee)
            .await?
            .ok_or_else(|| CoreError::not_found("employee", assignee))?;
        let basis = basis_for(history, prompt_estimate(&profile.instructions, objective));
        let needs = ModelNeeds {
            tools: profile.uses_tools,
            vision: profile.needs_vision,
            task_kind,
            policy: profile.model_policy,
        };
        // The same choice the run's first step makes, without calling a model.
        let (account_id, model_id) = match chosen {
            Some(m) => (m.account_id, m.model_id.clone()),
            None => match RoutedModels::new(&self.db, self.router.clone())
                .select(&needs, 0, &[])
                .await
            {
                Ok(p) => (p.account_id, p.model_id),
                Err(e) => return Ok(no_model(basis, &e.message)),
            },
        };
        let registered = self
            .gateway
            .models(Some(account_id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model_id);
        let account_name = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .find(|a| a.id == account_id)
            .map(|a| a.display_name)
            .unwrap_or_default();
        let pricing = registered.as_ref().and_then(|m| m.info.pricing.clone());
        let cost = pricing.as_ref().and_then(|p| cost_range(p, &basis));
        Ok(CostPreview {
            model: Some(PreviewModel {
                account_id,
                account_name,
                model_name: registered
                    .map(|m| m.info.display_name)
                    .unwrap_or_else(|| model_id.clone()),
                model_id,
            }),
            no_model: None,
            pricing,
            basis,
            cost,
        })
    }

    /// What a task has spent so far and the caps that apply to it.
    pub async fn task_spend_meter(&self, task_id: TaskId) -> CoreResult<SpendMeter> {
        let task = self.tasks.get_task(task_id).await?;
        let spend = AnalyticsService::new(self.db.clone())
            .task_spend(task_id)
            .await?;
        let caps = self.budget.status(task.company, task.assignee).await?;
        Ok(SpendMeter {
            spend,
            caps,
            warn_pct: WARN_PCT,
        })
    }
}

fn basis_for(history: Option<&TaskHistory>, input_tokens: u32) -> TokenBasis {
    match history {
        Some(h) => TokenBasis::from_history(h),
        None => TokenBasis::OneCall {
            input_tokens,
            output_reserve: OUTPUT_RESERVE,
        },
    }
}

fn no_model(basis: TokenBasis, why: &str) -> CostPreview {
    CostPreview {
        model: None,
        no_model: Some(why.to_string()),
        pricing: None,
        basis,
        cost: None,
    }
}

#[cfg(test)]
#[path = "task_cost_tests.rs"]
mod tests;
