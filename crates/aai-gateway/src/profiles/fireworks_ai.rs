//! Fireworks AI profile. Facts from `docs/integrations/providers/fireworks-ai.md`
//! (checked 2026-12-18) and the List Models schema at
//! https://docs.fireworks.ai/api-reference/list-models.md (`gatewayModel`).

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// fireworks-ai.md "Base URL and endpoints": `{base}/models` is not documented;
/// public serverless models come from this account-scoped control-plane list,
/// paged with `pageSize`/`pageToken` (`nextPageToken` in the response).
pub const SERVERLESS_MODELS_URL: &str =
    "https://api.fireworks.ai/v1/accounts/fireworks/models?filter=supports_serverless%3Dtrue";

/// fireworks-ai.md "Rate limits and usage info" → error codes (tracker GW-30).
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // 412: account suspended. Per the billing FAQ this happens when the
        // starter credit runs out with no payment method on file, so it is a
        // funding problem on this account (AccountUnavailable), not a bad request.
        412 => Some(ProviderError::QuotaExhausted(format!(
            "Fireworks account suspended: {}",
            truncate(body, 400)
        ))),
        // 402, 401/403, 429 (honour Retry-After), 5xx incl. 520, 404, 413 all
        // match the generic rules.
        _ => None,
    }
}

/// fireworks-ai.md "Model discovery": `{models:[...], nextPageToken, totalSize}`.
/// Per model: `name` (resource name, which is the inference model id,
/// e.g. `accounts/fireworks/models/<name>`), `displayName`, `contextLength`,
/// `supportsTools`, `supportsImageInput`, `state`, `kind`. No price field.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json.get("models")?.as_array()?;
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    // `state` enum: STATE_UNSPECIFIED, UPLOADING, VALIDATING, READY, FAILED.
    // Only READY models can serve; a missing state is kept.
    if m["state"].as_str().is_some_and(|s| s != "READY") {
        return None;
    }
    let id = m["name"].as_str()?;
    let mut info = ModelInfo::basic(id);
    if let Some(n) = m["displayName"].as_str().filter(|n| !n.is_empty()) {
        info.display_name = n.to_string();
    }
    info.context_window = m["contextLength"]
        .as_u64()
        .filter(|n| *n > 0)
        .map(|n| n as u32);
    info.capabilities.streaming = Support::Yes;
    if let Some(t) = m["supportsTools"].as_bool() {
        info.capabilities.tools = Support::from_bool(t);
    }
    if let Some(v) = m["supportsImageInput"].as_bool() {
        info.capabilities.vision = Support::from_bool(v);
    }
    if m["kind"].as_str() == Some("EMBEDDING_MODEL") {
        info.capabilities.embeddings = Support::Yes;
    }
    info.details = m.clone();
    Some(info)
}

/// fireworks-ai.md "Model discovery": no price field in the model list.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// fireworks-ai.md "OpenAI compatibility": `context_length_exceeded_behavior`
/// defaults to `truncate`, which silently lowers `max_tokens`. Send `error`
/// so oversized prompts fail visibly (GW-30). An explicit value is kept.
pub fn adjust_request(_model: &str, body: &mut Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.entry("context_length_exceeded_behavior")
            .or_insert_with(|| Value::String("error".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn suspended_account_is_unavailable_not_fatal() {
        let e = classify(412, "account suspended", None).unwrap();
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
        assert!(classify(402, "", None).is_none());
        assert!(classify(429, "", None).is_none());
        assert!(classify(520, "", None).is_none());
    }

    #[test]
    fn parses_account_scoped_list() {
        // gatewayListModelsResponse: models[], nextPageToken, totalSize.
        let v = json!({
            "models": [
                {"name": "accounts/fireworks/models/llama-v3p1-8b-instruct",
                 "displayName": "Llama 3.1 8B Instruct", "contextLength": 131072,
                 "supportsTools": true, "supportsImageInput": false,
                 "state": "READY", "kind": "HF_BASE_MODEL"},
                {"name": "accounts/fireworks/models/nomic-embed-text-v1p5",
                 "state": "READY", "kind": "EMBEDDING_MODEL"},
                {"name": "accounts/fireworks/models/uploading", "state": "UPLOADING"}
            ],
            "nextPageToken": "abc",
            "totalSize": 3
        });
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 2);
        let m = &models[0];
        assert_eq!(
            m.model_id,
            "accounts/fireworks/models/llama-v3p1-8b-instruct"
        );
        assert_eq!(m.display_name, "Llama 3.1 8B Instruct");
        assert_eq!(m.context_window, Some(131072));
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
        assert!(m.pricing.is_none());
        assert_eq!(models[1].capabilities.embeddings, Support::Yes);
    }

    #[test]
    fn openai_shaped_list_is_left_to_generic() {
        assert!(parse_models(&json!({"data": []})).is_none());
    }

    #[test]
    fn asks_for_error_on_context_overflow() {
        let mut b = json!({"model": "m", "messages": []});
        adjust_request("m", &mut b);
        assert_eq!(b["context_length_exceeded_behavior"], "error");
        let mut b = json!({"context_length_exceeded_behavior": "truncate"});
        adjust_request("m", &mut b);
        assert_eq!(b["context_length_exceeded_behavior"], "truncate");
    }
}
