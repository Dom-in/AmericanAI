//! AI/ML API profile. Facts from `docs/integrations/providers/aimlapi.md`
//! (checked 2026-12-18) and the model-list reference at
//! https://docs.aimlapi.com/api-references/service-endpoints/complete-model-list.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};
use serde_json::Value;
use std::time::Duration;

/// aimlapi.md "Model discovery" and "Integration notes" (tracker GW-40): the
/// list returns 1,500+ models of every type unless filtered, and prices and
/// capabilities only with `include`. The list needs no key, so it is not a
/// connection test.
pub const MODELS_QUERY: &str =
    "type=openai/chat-completions&include=pricing,capabilities,modalities";

/// Model `type` of chat models.
const CHAT_TYPE: &str = "openai/chat-completions";

/// aimlapi.md "Rate limits and usage info" → error messages, and "Integration
/// notes" → error classification (tracker GW-38). Body shape:
/// `{message, path, requestId, statusCode, timestamp}`.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    let msg = || truncate(body, 400);
    match status {
        // "You've run out of credits. Please top up your balance..."
        403 if body.contains("run out of credits") => Some(ProviderError::QuotaExhausted(msg())),
        // "Usage policy restriction: ..." is a per-request content block: the
        // account is fine, and the request will not pass anywhere as is.
        403 if body.contains("Usage policy restriction") => {
            Some(ProviderError::InvalidRequest(msg()))
        }
        // "Unsupported value: ..." means this model's parameter schema rejects
        // the request; another model may accept it.
        400 if body.contains("Unsupported value") => Some(ProviderError::Unsupported(msg())),
        // 401, 404, 429, 5xx and "Body validation error!" (400) are generic.
        _ => None,
    }
}

/// aimlapi.md "Model discovery": `{object:"list", data:[...]}` where each item
/// has `id`, `aliases`, `type`, `tags` and `info` (`name`, `contextLength`,
/// `outputMax`, ...), plus `modalities`, `capabilities[]` and `pricing` when
/// requested. Only `type == "openai/chat-completions"` is kept.
/// Returns `None` when items carry neither `type` nor `info`.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array().or_else(|| json.as_array())?;
    if !items
        .iter()
        .any(|m| m.get("type").is_some() || m.get("info").is_some())
    {
        return None;
    }
    Some(Ok(items
        .iter()
        .filter(|m| m["type"].as_str() == Some(CHAT_TYPE))
        .filter_map(parse_model)
        .collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let id = m["id"].as_str()?;
    let mut info = ModelInfo::basic(id);
    let i = &m["info"];
    if let Some(n) = i["name"].as_str() {
        info.display_name = n.to_string();
    }
    info.context_window = i["contextLength"].as_u64().map(|n| n as u32);
    info.max_output_tokens = i["outputMax"].as_u64().map(|n| n as u32);

    if let Some(caps) = m["capabilities"].as_array() {
        let has = |c: &str| caps.iter().any(|v| v.as_str() == Some(c));
        info.capabilities.streaming = Support::from_bool(has("streaming"));
        info.capabilities.tools = Support::from_bool(has("tools"));
        info.capabilities.structured_output = Support::from_bool(has("structured_output"));
        info.capabilities.vision = Support::from_bool(has("vision"));
    }
    if let Some(input) = m["modalities"]["input"].as_array() {
        let has = |x: &str| input.iter().any(|v| v.as_str() == Some(x));
        if has("image") {
            info.capabilities.vision = Support::Yes;
        }
        info.capabilities.audio_input = Support::from_bool(has("audio"));
    }
    info.pricing = pricing(&m["pricing"]);
    info.details = m.clone();
    Some(info)
}

/// `pricing: {kind, currency, units:[{name, measure, price, per}]}`. `price`
/// is charged per `per` units. Converted only for `name == "token"` units in
/// USD with a positive `per`, and only when both an input and an output price
/// are present; otherwise the price stays unknown. The docs' example shows
/// only `measure: "output"`; an input unit is assumed to use `"input"`, and if
/// it does not, no price is stored rather than a half-known one.
fn pricing(p: &Value) -> Option<Pricing> {
    if p["currency"].as_str() != Some("USD") {
        return None;
    }
    let per_token = |measure: &str| {
        p["units"].as_array()?.iter().find_map(|u| {
            if u["name"].as_str() != Some("token") || u["measure"].as_str() != Some(measure) {
                return None;
            }
            let per = u["per"].as_f64().filter(|n| *n > 0.0)?;
            PRICE.usd_per_million(u["price"].as_f64()? / per)
        })
    };
    Some(Pricing {
        input_per_mtok: per_token("input")?,
        output_per_mtok: per_token("output")?,
        source: InfoSource::Provider,
    })
}

/// Unit prices are normalised to USD per token (`price / per`) before this
/// spec converts them.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// aimlapi.md "OpenAI compatibility": supported parameters are per model and
/// not listed in a form usable here, so nothing is removed; a rejection comes
/// back as 400 "Unsupported value" (see `classify`).
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    fn err(message: &str, status: u16) -> String {
        json!({"message": message, "path": "/v1/chat/completions", "requestId": "r",
            "statusCode": status, "timestamp": "2026-12-18T00:00:00Z"})
        .to_string()
    }

    #[test]
    fn credits_403_is_quota_and_policy_403_is_fatal() {
        let e = classify(
            403,
            &err("You've run out of credits. Please top up your balance", 403),
            None,
        )
        .unwrap();
        assert!(matches!(e, ProviderError::QuotaExhausted(_)));
        let e = classify(403, &err("Usage policy restriction: blocked", 403), None).unwrap();
        assert_eq!(e.class(), FailureClass::Fatal);
    }

    #[test]
    fn unsupported_value_tries_another_model() {
        let body = err(
            "Unsupported value: 'messages[0].role' does not support 'system' with this model",
            400,
        );
        assert_eq!(
            classify(400, &body, None).unwrap().class(),
            FailureClass::ModelIncompatible
        );
        assert!(classify(400, &err("Body validation error!", 400), None).is_none());
        assert!(
            classify(
                401,
                &err("This request requires a valid API key", 401),
                None
            )
            .is_none()
        );
    }

    #[test]
    fn keeps_chat_models_and_reads_info_and_pricing() {
        let v = json!({"object": "list", "data": [
            {"id": "openai/gpt-4o", "aliases": ["gpt-4o"], "type": "openai/chat-completions",
             "tags": [], "info": {"name": "GPT-4o", "developer": "OpenAI",
                "contextLength": 128000, "outputMax": 16384},
             "modalities": {"input": ["text", "image"], "output": ["text"]},
             "capabilities": ["tools", "parallel_tool_calls", "streaming", "structured_output", "vision"],
             "pricing": {"kind": "fixed", "currency": "USD", "units": [
                {"name": "token", "measure": "input", "price": 2.6, "per": 1000000},
                {"name": "token", "measure": "output", "price": 3.25, "per": 1000000}]}},
            {"id": "flux/schnell", "type": "image", "info": {"name": "Flux"}}
        ]});
        let models = parse_models(&v).unwrap().unwrap();
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.display_name, "GPT-4o");
        assert_eq!(m.context_window, Some(128000));
        assert_eq!(m.max_output_tokens, Some(16384));
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::Yes);
        let p = m.pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 2.6).abs() < 1e-9);
        assert!((p.output_per_mtok - 3.25).abs() < 1e-9);
    }

    #[test]
    fn partial_or_foreign_pricing_stays_unknown() {
        let only_output = json!({"kind": "fixed", "currency": "USD", "units": [
            {"name": "token", "measure": "output", "price": 3.25, "per": 1000000}]});
        assert!(pricing(&only_output).is_none());
        let per_thousand = json!({"currency": "USD", "units": [
            {"name": "token", "measure": "input", "price": 0.002, "per": 1000},
            {"name": "token", "measure": "output", "price": 0.004, "per": 1000}]});
        let p = pricing(&per_thousand).unwrap();
        assert!((p.input_per_mtok - 2.0).abs() < 1e-9);
        assert!(pricing(&json!({"currency": "EUR", "units": []})).is_none());
        assert!(parse_models(&json!({"data": [{"id": "x"}]})).is_none());
    }
}
