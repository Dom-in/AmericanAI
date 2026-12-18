//! Baseten Model APIs profile.
//!
//! Source for every fact here: `docs/integrations/providers/baseten.md`.
//! The truncated-stream issue (tracker GW-6) belongs to the stream reader in
//! the core, not to this profile.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// Prices are "per million input, cached input and output tokens" (doc:
/// "Pricing and free tier"); the management API's
/// `cost_per_million_input_tokens` / `_output_tokens` are "already per
/// million, no 1e6 multiplication" (doc: "Integration notes").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

/// The doc's mapping (401/403 Auth, 402 QuotaExhausted, 404 ModelNotFound,
/// 413 ContextTooLong, 429 and 529 RateLimited with Retry-After, 5xx Server)
/// is what `from_http` already does, and plain-string bodies
/// (`{"error": "<message>"}`) still reach its keyword checks (doc:
/// "Integration notes"). The budget-reached status is **unconfirmed**.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// Two shapes:
/// - Management API (`GET https://api.baseten.co/v1/model_apis[/{name}]`):
///   `name`, `display_name`, `context_length`, and `team_details[]` with
///   `cost_per_million_input_tokens` / `cost_per_million_output_tokens`;
///   the top-level cost fields are deprecated but read as a fallback (doc:
///   "Model discovery"). The list wrapper is **unconfirmed**, so a single
///   object, a bare array, `data[]` and `model_apis[]` are accepted.
/// - Inference `GET /v1/models`: field names are **unconfirmed**, so only
///   `id` and a `context_length` / `context_window` are read and no price is
///   stored from it.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items: Vec<&Value> = if let Some(a) = json
        .as_array()
        .or_else(|| json["data"].as_array())
        .or_else(|| json["model_apis"].as_array())
    {
        a.iter().collect()
    } else if json["name"].is_string() {
        vec![json]
    } else {
        return None;
    };
    Some(Ok(items.into_iter().filter_map(parse_item).collect()))
}

fn parse_item(m: &Value) -> Option<ModelInfo> {
    let management = m["team_details"].is_array() || m["cost_per_million_input_tokens"].is_number();
    let id = if management {
        m["name"].as_str()?
    } else {
        m["id"].as_str()?
    };
    let mut info = ModelInfo::basic(id);
    if let Some(n) = m["display_name"].as_str() {
        info.display_name = n.to_string();
    }
    info.context_window = ["context_length", "context_window"]
        .iter()
        .find_map(|k| m[*k].as_u64())
        .map(|n| n as u32);
    if management {
        let team = &m["team_details"][0];
        let price = |k: &str| PRICE.usd_per_million(team[k].as_f64().or(m[k].as_f64())?);
        if let (Some(i), Some(o)) = (
            price("cost_per_million_input_tokens"),
            price("cost_per_million_output_tokens"),
        ) {
            info.pricing = Some(Pricing {
                input_per_mtok: i,
                output_per_mtok: o,
                source: InfoSource::Provider,
            });
        }
        // "The language models in this table support tool calling,
        // structured outputs, and JSON mode." (doc: "Capabilities")
        info.capabilities.tools = Support::Yes;
        info.capabilities.structured_output = Support::Yes;
    }
    info.capabilities.streaming = Support::Yes;
    info.details = m.clone();
    Some(info)
}

/// Allowed tool options "vary by model" but are not listed (doc: "OpenAI
/// compatibility"), so nothing is rewritten.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Field names from the management API schema quoted in the doc; prices
    /// from its pricing examples (GPT OSS 120B $0.10 in / $0.50 out).
    fn management() -> Value {
        json!({
            "name": "openai/gpt-oss-120b",
            "display_name": "GPT OSS 120B",
            "description": "OpenAI open-weight model",
            "model_family": "gpt-oss",
            "release_date": "2025-08-05",
            "invoke_url": "https://inference.baseten.co/v1",
            "context_length": 128000,
            "cost_per_million_cached_input_tokens": 0.05,
            "team_details": [{
                "rate_limits": {"rpm": 120, "tpm": 1000000},
                "cost_per_million_input_tokens": 0.10,
                "cost_per_million_output_tokens": 0.50
            }]
        })
    }

    #[test]
    fn management_single_model() {
        let models = parse_models(&management()).unwrap().unwrap();
        let m = &models[0];
        assert_eq!(m.model_id, "openai/gpt-oss-120b");
        assert_eq!(m.display_name, "GPT OSS 120B");
        assert_eq!(m.context_window, Some(128000));
        let p = m.pricing.as_ref().unwrap();
        assert_eq!((p.input_per_mtok, p.output_per_mtok), (0.10, 0.50));
        assert_eq!(m.capabilities.tools, Support::Yes);
    }

    #[test]
    fn management_list_and_deprecated_fields() {
        let old = json!({"name": "zai-org/GLM-5.3", "context_length": 200000,
            "cost_per_million_input_tokens": 0.6, "cost_per_million_output_tokens": 2.2});
        let body = json!({"model_apis": [management(), old]});
        let models = parse_models(&body).unwrap().unwrap();
        assert_eq!(models.len(), 2);
        let p = models[1].pricing.as_ref().unwrap();
        assert_eq!((p.input_per_mtok, p.output_per_mtok), (0.6, 2.2));
    }

    #[test]
    fn inference_list_stores_no_price() {
        let body = json!({"object": "list", "data": [{"id": "deepseek-ai/DeepSeek-V4.1-Flash",
            "object": "model", "context_length": 163840, "pricing": {"prompt": 0.3}}]});
        let models = parse_models(&body).unwrap().unwrap();
        assert_eq!(models[0].context_window, Some(163840));
        assert_eq!(models[0].pricing, None);
        assert_eq!(models[0].capabilities.tools, Support::Unknown);
    }

    #[test]
    fn errors_use_generic_rules() {
        assert_eq!(classify(529, r#"{"error": "overloaded"}"#, None), None);
        let d = Some(Duration::from_secs(5));
        assert_eq!(
            ProviderError::from_http(529, r#"{"error": "overloaded"}"#, d),
            ProviderError::RateLimited { retry_after: d }
        );
        assert!(matches!(
            ProviderError::from_http(
                404,
                r#"{"error": {"code": 404, "message": "Model not found", "param": "model"}}"#,
                None
            ),
            ProviderError::ModelNotFound(_)
        ));
    }
}
