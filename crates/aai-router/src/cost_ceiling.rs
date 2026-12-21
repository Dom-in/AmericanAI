//! The output limit under a routing cost ceiling.
//!
//! A cost ceiling (`max_cost_per_request_usd`, the request's own or its
//! policy's) is checked against an estimate. With no output limit on the
//! request a provider may write far more than that estimate counted, so the
//! ceiling would not hold. Under a ceiling, a request with no limit of its
//! own gets the one counted: what its thinking level allows, else
//! [`aai_gateway::effort::CAPPED_DEFAULT_MAX_TOKENS`], never above the
//! model's own output limit. Without a ceiling the request is left as it is.

use crate::request::RoutingRequest;

/// The limit to set on `request` for a model whose own output limit is
/// `model_max`, or `None` when no ceiling applies or the request sets one.
pub fn capped_limit(request: &RoutingRequest, model_max: Option<u32>) -> Option<u32> {
    request.preferences.max_cost_per_request_usd?;
    aai_gateway::effort::capped_output_limit(&request.chat, model_max)
}
