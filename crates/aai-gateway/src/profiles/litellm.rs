//! LiteLLM Proxy profile (tracker GW-3).
//!
//! Source for every fact here: `docs/integrations/providers/litellm.md`.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// Cost-map fields `input_cost_per_token` / `output_cost_per_token` are
/// "USD per token" (doc: "Model discovery").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// Error body: `{"error": {"message", "type", "param", "code"}}` with `code`
/// the HTTP status as a string (doc: "OpenAI compatibility"). Rules from the
/// doc's "Rate limits and usage info" and "Recommended FailureClass mapping":
/// - 422 or 429 with `budget_exceeded` → QuotaExhausted (422 is the default
///   since v1.104.0; 429 is common config and older releases).
/// - 400 `ContextWindowExceededError` → ContextTooLong.
/// - 403 `key_model_access_denied` → ModelNotFound (the key may not use this
///   model; other models on the same key still work).
///
/// Everything else (401, 404, 429 throttling, 5xx) fits the generic rules.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    let lower = body.to_ascii_lowercase();
    let msg = || truncate(body, 400);
    match status {
        422 | 429 if lower.contains("budget_exceeded") => {
            Some(ProviderError::QuotaExhausted(msg()))
        }
        400 if lower.contains("contextwindowexceedederror") => {
            Some(ProviderError::ContextTooLong(msg()))
        }
        403 if lower.contains("key_model_access_denied") => {
            Some(ProviderError::ModelNotFound(msg()))
        }
        _ => None,
    }
}

/// `GET /model/info` (doc: "Model discovery"): deployments with `model_info`
/// merged with LiteLLM's cost map. The exact top-level layout is
/// **unconfirmed** in the doc ("for example `data[]` with `model_name`,
/// `litellm_params`, `model_info`"), so this reads `data[]` entries that
/// carry `model_name`, taking cost-map fields from `model_info` or the entry
/// itself. Any other body (such as the plain `/v1/models` list) returns
/// `None` so the generic parser handles it. Entries with a `mode` other than
/// `chat` are skipped; several deployments of one model group keep the first.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    if !items.iter().any(|e| e["model_name"].is_string()) {
        return None;
    }
    let mut out: Vec<ModelInfo> = Vec::new();
    for e in items {
        if let Some(info) = parse_entry(e)
            && !out.iter().any(|m| m.model_id == info.model_id)
        {
            out.push(info);
        }
    }
    Some(Ok(out))
}

fn parse_entry(e: &Value) -> Option<ModelInfo> {
    let name = e["model_name"].as_str()?;
    let mi = if e["model_info"].is_object() {
        &e["model_info"]
    } else {
        e
    };
    if mi["mode"].as_str().is_some_and(|m| m != "chat") {
        return None;
    }
    let mut info = ModelInfo::basic(name);
    info.context_window = mi["max_input_tokens"].as_u64().map(|n| n as u32);
    info.max_output_tokens = mi["max_output_tokens"].as_u64().map(|n| n as u32);
    let price = |k: &str| PRICE.usd_per_million(mi[k].as_f64()?);
    if let (Some(i), Some(o)) = (
        price("input_cost_per_token"),
        price("output_cost_per_token"),
    ) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    }
    // "an omitted flag is shown as `null`: no claim" → Unknown.
    let flag = |k: &str| mi[k].as_bool().map_or(Support::Unknown, Support::from_bool);
    let caps = &mut info.capabilities;
    caps.streaming = Support::Yes;
    caps.tools = flag("supports_function_calling");
    caps.vision = flag("supports_vision");
    caps.structured_output = flag("supports_response_schema");
    caps.reasoning = flag("supports_reasoning");
    info.details = e.clone();
    Some(info)
}

/// Nothing documented as rejected by the proxy itself.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn budget_exceeded_is_quota_on_422_and_429() {
        // Shape from the error reference: type budget_exceeded, code as string.
        let body = r#"{"error":{"message":"Budget has been exceeded! Current cost: 10.2, Max budget: 10.0","type":"budget_exceeded","param":"None","code":"422"}}"#;
        assert!(matches!(
            classify(422, body, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
        let body429 = body.replace("\"422\"", "\"429\"");
        assert!(matches!(
            classify(429, &body429, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
    }

    #[test]
    fn throttling_429_uses_generic_rule() {
        let body = r#"{"error":{"message":"No deployments available for selected model","type":"throttling_error","param":"None","code":"429"}}"#;
        assert_eq!(classify(429, body, None), None);
        assert!(matches!(
            ProviderError::from_http(429, body, None),
            ProviderError::RateLimited { .. }
        ));
    }

    #[test]
    fn context_and_model_access() {
        let ctx = r#"{"error":{"message":"litellm.ContextWindowExceededError: OpenAIException - input too big","type":"invalid_request_error","param":"None","code":"400"}}"#;
        assert!(matches!(
            classify(400, ctx, None),
            Some(ProviderError::ContextTooLong(_))
        ));
        let denied = r#"{"error":{"message":"key not allowed to access model","type":"key_model_access_denied","param":"model","code":"403"}}"#;
        assert!(matches!(
            classify(403, denied, None),
            Some(ProviderError::ModelNotFound(_))
        ));
        assert_eq!(
            classify(401, r#"{"error":{"type":"expired_key"}}"#, None),
            None
        );
    }

    #[test]
    fn parses_model_info() {
        // Cost-map field names from the doc; layout as the doc's example.
        let body = json!({"data": [
            {"model_name": "gpt-4o", "litellm_params": {"model": "openai/gpt-4o"},
             "model_info": {"max_input_tokens": 128000, "max_output_tokens": 16384,
                "input_cost_per_token": 0.0000025, "output_cost_per_token": 0.00001,
                "mode": "chat", "supports_function_calling": true, "supports_vision": true,
                "supports_response_schema": true, "supports_reasoning": null}},
            {"model_name": "gpt-4o", "model_info": {"mode": "chat"}},
            {"model_name": "embed", "model_info": {"mode": "embedding"}}
        ]});
        let models = parse_models(&body).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.context_window, Some(128000));
        assert_eq!(m.max_output_tokens, Some(16384));
        let p = m.pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 2.5).abs() < 1e-9);
        assert!((p.output_per_mtok - 10.0).abs() < 1e-9);
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.reasoning, Support::Unknown);
    }

    #[test]
    fn plain_models_list_falls_back() {
        let body = json!({"object": "list", "data": [{"id": "gpt-4o", "object": "model"}]});
        assert!(parse_models(&body).is_none());
    }
}
