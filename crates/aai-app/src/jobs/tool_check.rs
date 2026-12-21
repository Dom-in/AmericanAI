//! "Check it now" in the hire step: can this model use tools?
//!
//! An employee needs a model that can use tools, and some providers do not
//! say which of theirs can. After a person's click one small real request
//! asks the model to call a harmless made-up tool (`aai_models::ToolQuestion`,
//! the lab's own question). A correct call, or an answer without one, is
//! stored for that account and model, apart from what the provider reports;
//! the staffing rules then read it like the lab's probe. A request that
//! failed or was cut short says nothing about the model and is not stored.
//!
//! Nothing calls this on its own, and nothing here retries.

use super::ask_once::{AiSkip, Skipped};
use super::hire::{HireModelRef, hiring_human};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::chat::clicked_by_owner;
use crate::model_probe::catalog_err;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::{PLAN_IS_THE_OWNERS, StopReason};
use aai_models::{ToolQuestion, Verdict};
use aai_security::Actor;
use aai_staffing::{ConnectionKind, Price, Support};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Output limit of the one request: a tool call is short, but some models
/// think first.
const MAX_OUTPUT: u32 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCheckRequest {
    /// Who pays, and whose limits and pauses count.
    pub company_id: CompanyId,
    pub model: HireModelRef,
}

/// A stored result, as the hire step shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToolsTested {
    pub passed: bool,
    pub at: DateTime<Utc>,
}

/// What one check costs, said before the click.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckCost {
    /// It runs on this computer, or the AI service lists the model as free.
    Free,
    /// One request of the owner's own plan; no money is charged.
    Plan,
    /// At most this, in US dollars, at the listed price.
    Usd { at_most: f64 },
    /// No price is listed.
    Unknown,
}

/// The most one check of `model_id` costs at `price`: the same estimate the
/// spending limits are checked with before it is sent.
pub(super) fn check_cost(price: &Price, local: bool, model_id: &str) -> CheckCost {
    let request = ToolQuestion::new().request(model_id, MAX_OUTPUT);
    let (input, output) = (request.estimate_tokens(), request.max_tokens.unwrap_or(0));
    match price {
        _ if local => CheckCost::Free,
        Price::Local | Price::FreeTier => CheckCost::Free,
        Price::Subscription => CheckCost::Plan,
        Price::Paid {
            input_per_mtok,
            output_per_mtok,
        } => CheckCost::Usd {
            at_most: (f64::from(input) * input_per_mtok + f64::from(output) * output_per_mtok)
                / 1_000_000.0,
        },
        Price::Unknown => CheckCost::Unknown,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ToolCheckRun {
    /// The model answered; the result is stored.
    Checked { tested: ToolsTested },
    /// Nothing was learned about the model, so nothing is stored.
    NotChecked {
        why: AiSkip,
        detail: Option<String>,
        /// Whether a request was sent, so it may have cost something.
        request_sent: bool,
    },
}

impl AppCore {
    /// See the module docs. Refused when the answer is already known.
    pub async fn check_model_tools(
        &self,
        actor: &Actor,
        req: &ToolCheckRequest,
    ) -> CoreResult<ToolCheckRun> {
        hiring_human(actor, req.company_id)?;
        let model = &req.model;
        let pool = self.connected_pool().await?;
        let known = pool
            .entries
            .iter()
            .find(|e| e.connection_id == model.account_id && e.facts.key.model_id == model.model_id)
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "{} is not connected on that account",
                    model.model_id
                ))
            })?;
        if known.facts.capabilities.tools == Support::No {
            return Err(CoreError::Invalid(format!(
                "its provider says that {} cannot use tools",
                known.facts.display_name
            )));
        }
        if known.facts.tools() == Support::Yes {
            return Err(CoreError::Invalid(format!(
                "{} can already use tools; no check is needed",
                known.facts.display_name
            )));
        }
        // A personal plan is the owner's own: an admin's click may not use it.
        let by_owner = clicked_by_owner(actor) == Some(true);
        if known.kind == ConnectionKind::Subscription && !by_owner {
            return Err(CoreError::PermissionDenied(PLAN_IS_THE_OWNERS.into()));
        }

        let question = ToolQuestion::new();
        let request = question.request(&model.model_id, MAX_OUTPUT);
        let reply = self
            .ask_once(req.company_id, model, &request, "tool_check", by_owner)
            .await?;
        let (run, seen) = match reply {
            Err(Skipped(why, detail, request_sent)) => (
                ToolCheckRun::NotChecked {
                    why,
                    detail: detail.clone(),
                    request_sent,
                },
                detail,
            ),
            // Cut short before it could call anything: that is no answer.
            Ok(r)
                if r.tool_calls().next().is_none()
                    && matches!(
                        r.stop_reason,
                        StopReason::MaxTokens | StopReason::ContentFilter
                    ) =>
            {
                (
                    ToolCheckRun::NotChecked {
                        why: AiSkip::Unusable,
                        detail: None,
                        request_sent: true,
                    },
                    Some("the answer was cut short".to_string()),
                )
            }
            Ok(r) => {
                let judged = question.judge(&r);
                let stored = self
                    .catalog
                    .record_tool_check(
                        model.account_id,
                        &model.model_id,
                        judged.verdict == Verdict::Passed,
                        &judged.detail,
                    )
                    .await
                    .map_err(catalog_err)?;
                (
                    ToolCheckRun::Checked {
                        tested: ToolsTested {
                            passed: stored.passed,
                            at: stored.checked_at,
                        },
                    },
                    Some(stored.detail),
                )
            }
        };
        self.record_change(
            actor,
            ChangeRecord::new("model.tool_check", "model")
                .id(&model.model_id)
                .company(req.company_id)
                .details(json!({
                    "account_id": known.connection_id,
                    "provider": known.facts.key.provider,
                    "model_id": known.facts.key.model_id,
                    "result": run,
                    "seen": seen,
                })),
        )
        .await;
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_is_the_one_the_limits_use() {
        let paid = Price::Paid {
            input_per_mtok: 1.0,
            output_per_mtok: 2.0,
        };
        let CheckCost::Usd { at_most } = check_cost(&paid, false, "m") else {
            panic!("expected a price");
        };
        let request = ToolQuestion::new().request("m", MAX_OUTPUT);
        let expected = (f64::from(request.estimate_tokens()) + 2.0 * f64::from(MAX_OUTPUT)) / 1e6;
        assert!(
            (at_most - expected).abs() < 1e-12,
            "{at_most} != {expected}"
        );
        assert!((0.002..0.003).contains(&at_most), "{at_most}");
        assert_eq!(
            check_cost(&Price::Subscription, false, "m"),
            CheckCost::Plan
        );
        assert_eq!(check_cost(&Price::FreeTier, false, "m"), CheckCost::Free);
        assert_eq!(check_cost(&paid, true, "m"), CheckCost::Free, "local");
        assert_eq!(check_cost(&Price::Unknown, false, "m"), CheckCost::Unknown);
    }
}
