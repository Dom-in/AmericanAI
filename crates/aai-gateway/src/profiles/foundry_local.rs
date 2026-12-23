//! Microsoft Foundry Local profile (added in 0.1.5). Facts from
//! https://learn.microsoft.com/en-us/azure/foundry-local/reference/reference-rest
//! (read 2026-12-22): `GET /openai/models` returns a plain JSON array of
//! model ids, e.g. `["Phi-4-mini-instruct-generic-cpu", ...]`.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};
use serde_json::Value;
use std::time::Duration;

/// Runs on this computer: nothing is charged per message.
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

/// The array of strings; any other shape goes to the generic parser.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json.as_array()?;
    if items.is_empty() || !items.iter().all(Value::is_string) {
        return None;
    }
    Some(Ok(items
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(|id| {
            let mut m = ModelInfo::basic(id);
            m.pricing = Some(Pricing {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                source: InfoSource::Local,
            });
            m.capabilities.streaming = Support::Yes;
            m
        })
        .collect()))
}

pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_the_documented_array_of_ids() {
        let v = json!([
            "Phi-4-mini-instruct-generic-cpu",
            "qwen2.5-0.5b-instruct-generic-gpu"
        ]);
        let list = parse_models(&v).unwrap().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].model_id, "Phi-4-mini-instruct-generic-cpu");
        assert_eq!(list[0].pricing.as_ref().unwrap().source, InfoSource::Local);
    }

    #[test]
    fn other_shapes_fall_back_to_the_generic_parser() {
        assert!(parse_models(&json!({"data": [{"id": "x"}]})).is_none());
        assert!(parse_models(&json!([])).is_none());
        assert!(parse_models(&json!([{"id": "x"}])).is_none());
        assert!(classify(500, "", None).is_none());
    }
}
