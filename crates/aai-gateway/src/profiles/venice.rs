//! Venice.ai profile (added in 0.1.5). Facts from
//! https://docs.venice.ai/api-reference/endpoint/chat/completions and
//! https://docs.venice.ai/api-reference/endpoint/models/list (read 2026-12-22).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// Prices sit in `model_spec.pricing` (USD and DIEM per million tokens), not
/// in the top-level fields the generic parser reads; none are stored.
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

/// Venice adds a system prompt of its own unless
/// `venice_parameters.include_venice_system_prompt` is false. The app sends
/// the employee's own instructions, so Venice's is switched off unless the
/// request already says otherwise.
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let params = obj
        .entry("venice_parameters")
        .or_insert_with(|| Value::Object(Default::default()));
    if let Some(p) = params.as_object_mut() {
        p.entry("include_venice_system_prompt")
            .or_insert(Value::Bool(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::openai_compat::models;
    use serde_json::json;

    #[test]
    fn switches_off_the_venice_system_prompt() {
        let mut body = json!({"model": "m", "messages": []});
        adjust_request("m", &mut body);
        assert_eq!(
            body["venice_parameters"]["include_venice_system_prompt"],
            false
        );
        let mut kept = json!({"venice_parameters": {"include_venice_system_prompt": true, "x": 1}});
        adjust_request("m", &mut kept);
        assert_eq!(
            kept["venice_parameters"]["include_venice_system_prompt"],
            true
        );
        assert_eq!(kept["venice_parameters"]["x"], 1);
    }

    /// Shape from the models/list page: context and prices inside `model_spec`.
    #[test]
    fn model_list_reads_ids_and_context_but_no_price() {
        let v = json!({"object": "list", "type": "text", "data": [{
            "id": "venice-uncensored", "object": "model", "type": "text",
            "owned_by": "venice.ai", "created": 1742262554, "context_length": 32768,
            "model_spec": {
                "availableContextTokens": 32768,
                "capabilities": {"supportsFunctionCalling": false, "supportsVision": false},
                "pricing": {"input": {"usd": 0.2, "diem": 0.2}, "output": {"usd": 0.9, "diem": 0.9}},
                "offline": false
            }
        }]});
        assert!(parse_models(&v).is_none());
        let m = &models::parse_models(&v, false, Some(PRICE))[0];
        assert_eq!(m.model_id, "venice-uncensored");
        assert_eq!(m.context_window, Some(32768));
        assert!(m.pricing.is_none());
        assert!(classify(401, "{}", None).is_none());
    }
}
