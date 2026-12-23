//! Shared profile for services added in 0.1.5 whose model list either has no
//! prices or has price fields whose unit their docs do not state (research:
//! docs/integrations/providers/more-services-0.1.5.md). Their lists are read
//! by the generic parser, but no price is ever taken from them: a missing
//! price shows as "Unknown", never as a guess. Errors use the generic rules.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::openai_compat::models;
    use serde_json::json;

    /// Featherless (https://featherless.ai/docs/api-reference-models) lists
    /// `pricing.prompt/completion` without a unit: it must not become a price.
    #[test]
    fn listed_prices_without_a_documented_unit_are_not_stored() {
        let v = json!({"object": "list", "data": [{
            "id": "Qwen/Qwen3-32B", "is_gated": false, "created": 1752000000,
            "model_class": "qwen3-32b", "owned_by": "Qwen", "context_length": 32768,
            "max_completion_tokens": 4096, "concurrency_cost": 2,
            "pricing": {"prompt": "0.1", "completion": "0.2"},
            "features": {"tool_use": true}
        }]});
        assert!(parse_models(&v).is_none());
        let m = &models::parse_models(&v, false, Some(PRICE))[0];
        assert_eq!(m.model_id, "Qwen/Qwen3-32B");
        assert_eq!(m.context_window, Some(32768));
        assert!(m.pricing.is_none());
        assert!(m.details.get("listed_price").is_none());
    }

    /// Nebius (https://docs.tokenfactory.nebius.com/api-reference/models/list-models)
    /// and StepFun (https://platform.stepfun.ai/docs/en/api-reference/models/list.md)
    /// document the plain OpenAI shape.
    #[test]
    fn plain_documented_lists_parse() {
        let nebius = json!({"object":"list","data":[{"id":"meta-llama/Llama-3.3-70B-Instruct","created":1717511223,"object":"model","owned_by":"system"}]});
        let stepfun = json!({"object":"list","data":[{"id":"step-5-preview","object":"model","created":1789747200,"owned_by":"stepai"}]});
        for (v, id) in [
            (nebius, "meta-llama/Llama-3.3-70B-Instruct"),
            (stepfun, "step-5-preview"),
        ] {
            let list = models::parse_models(&v, false, Some(PRICE));
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].model_id, id);
            assert!(list[0].pricing.is_none());
        }
        assert!(classify(402, "{}", None).is_none());
    }
}
