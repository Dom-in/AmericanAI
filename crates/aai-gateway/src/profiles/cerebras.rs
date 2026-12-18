//! Cerebras profile. Facts from `docs/integrations/providers/cerebras.md`
//! (checked 2026-12-18), plus the public-models example response at
//! https://inference-docs.cerebras.ai/api-reference/models/public-models.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};
use serde_json::Value;
use std::time::Duration;

/// cerebras.md "Model discovery": the public catalogue (no key) carries prices,
/// limits and capabilities; the authenticated `/v1/models` has ids only.
pub const PUBLIC_MODELS_URL: &str = "https://api.cerebras.ai/public/v1/models";

/// cerebras.md "Rate limits and usage info" → error codes: 400, 401, 402, 403,
/// 404, 413, 422, 429, 500, 503. Every one of them matches the generic rules,
/// and the JSON error body shape is not documented, so nothing is special-cased.
pub fn classify(
    _status: u16,
    _body: &str,
    _retry_after: Option<Duration>,
) -> Option<ProviderError> {
    None
}

/// cerebras.md "Model discovery". Parses the public catalogue in its default
/// format (`limits`, `capabilities`) or `?format=openrouter`
/// (`context_length`, `max_output_length`, `input_modalities`). Returns `None`
/// for the authenticated id-only list, which the generic parser handles.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array().or_else(|| json.as_array())?;
    let rich = items.iter().any(|m| {
        m.get("limits").is_some()
            || m.get("capabilities").is_some()
            || m.get("input_modalities").is_some()
            || m.get("max_output_length").is_some()
    });
    if !rich {
        return None;
    }
    Some(Ok(items.iter().filter_map(parse_model).collect()))
}

fn parse_model(m: &Value) -> Option<ModelInfo> {
    let id = m["id"].as_str()?;
    let mut info = ModelInfo::basic(id);
    if let Some(n) = m["name"].as_str() {
        info.display_name = n.to_string();
    }
    info.context_window = m["limits"]["max_context_length"]
        .as_u64()
        .or_else(|| m["context_length"].as_u64())
        .map(|n| n as u32);
    info.max_output_tokens = m["limits"]["max_completion_tokens"]
        .as_u64()
        .or_else(|| m["max_output_length"].as_u64())
        .map(|n| n as u32);

    // `pricing.prompt` / `pricing.completion`: USD per token, as strings.
    let price = |v: &Value| {
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .and_then(|p| PRICE.usd_per_million(p))
    };
    if let (Some(i), Some(o)) = (
        price(&m["pricing"]["prompt"]),
        price(&m["pricing"]["completion"]),
    ) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    }

    let caps = &m["capabilities"];
    let flag = |k: &str| caps[k].as_bool();
    info.capabilities.streaming = flag("streaming").map_or(Support::Yes, Support::from_bool);
    if let Some(t) = flag("tools").or(flag("function_calling")) {
        info.capabilities.tools = Support::from_bool(t);
    }
    if let Some(v) = flag("vision") {
        info.capabilities.vision = Support::from_bool(v);
    }
    if let Some(s) = flag("structured_outputs").or(flag("response_format")) {
        info.capabilities.structured_output = Support::from_bool(s);
    }
    if let Some(r) = flag("reasoning") {
        info.capabilities.reasoning = Support::from_bool(r);
    }
    // OpenRouter format: modalities at the top level, not under `architecture`.
    if let Some(mods) = m["input_modalities"].as_array() {
        let has = |x: &str| mods.iter().any(|v| v.as_str() == Some(x));
        info.capabilities.vision = Support::from_bool(has("image"));
        info.capabilities.audio_input = Support::from_bool(has("audio"));
    }
    // `supported_features` values are not listed in the docs, so not mapped.
    info.details = m.clone();
    Some(info)
}

/// cerebras.md "Model discovery": `pricing.prompt`/`completion` are USD per token.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerToken,
    currency: PriceCurrency::Usd,
};

/// cerebras.md "OpenAI compatibility":
/// - do not send `tool_stream`;
/// - `gpt-oss-120b` rejects a request with both `tools` and `response_format`;
/// - `json_object` requires `stream: false`.
pub fn adjust_request(model: &str, body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    obj.remove("tool_stream");
    let has_tools = obj
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|t| !t.is_empty());
    if model == "gpt-oss-120b" && has_tools {
        obj.remove("response_format");
    }
    let streaming = obj.get("stream").and_then(Value::as_bool) == Some(true);
    let json_object =
        obj.get("response_format").and_then(|r| r["type"].as_str()) == Some("json_object");
    if streaming && json_object {
        obj.remove("response_format");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Shape of the documented default-format example response.
    fn public_list() -> Value {
        json!({
            "object": "list",
            "data": [{
                "id": "gpt-oss-120b",
                "name": "OpenAI GPT OSS",
                "deprecated": false,
                "pricing": {"prompt": "0.00000035", "completion": "0.00000075"},
                "capabilities": {"streaming": true, "function_calling": true,
                    "structured_outputs": true, "vision": false, "json_mode": true,
                    "tools": true, "tool_choice": true, "parallel_tool_calls": true,
                    "response_format": true, "reasoning": true},
                "limits": {"max_context_length": 131072, "max_completion_tokens": 40960,
                    "requests_per_minute": null, "tokens_per_minute": null}
            }]
        })
    }

    #[test]
    fn parses_public_default_format() {
        let models = parse_models(&public_list()).unwrap().unwrap();
        let m = &models[0];
        assert_eq!(m.model_id, "gpt-oss-120b");
        assert_eq!(m.context_window, Some(131072));
        assert_eq!(m.max_output_tokens, Some(40960));
        let p = m.pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 0.35).abs() < 1e-9);
        assert!((p.output_per_mtok - 0.75).abs() < 1e-9);
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
        assert_eq!(m.capabilities.reasoning, Support::Yes);
    }

    #[test]
    fn parses_openrouter_format() {
        let v = json!({"data": [{"id": "m", "context_length": 65536, "max_output_length": 8192,
            "input_modalities": ["text", "image"], "output_modalities": ["text"],
            "pricing": {"prompt": "0.000001", "completion": "0.000002"}}]});
        let m = &parse_models(&v).unwrap().unwrap()[0];
        assert_eq!(m.context_window, Some(65536));
        assert_eq!(m.max_output_tokens, Some(8192));
        assert_eq!(m.capabilities.vision, Support::Yes);
    }

    #[test]
    fn id_only_list_uses_generic_parser() {
        let v = json!({"object": "list", "data": [{"id": "llama3.1-8b", "object": "model",
            "created": 0, "owned_by": "Meta"}]});
        assert!(parse_models(&v).is_none());
        assert!(classify(402, "", None).is_none());
    }

    #[test]
    fn adjusts_documented_conflicts() {
        let mut b = json!({"model": "gpt-oss-120b", "messages": [], "tool_stream": true,
            "tools": [{"type": "function"}], "response_format": {"type": "json_schema"}});
        adjust_request("gpt-oss-120b", &mut b);
        assert!(b.get("tool_stream").is_none());
        assert!(b.get("response_format").is_none());

        let mut b = json!({"stream": true, "response_format": {"type": "json_object"}});
        adjust_request("other", &mut b);
        assert!(b.get("response_format").is_none());

        let mut b =
            json!({"tools": [{"type": "function"}], "response_format": {"type": "json_schema"}});
        adjust_request("other", &mut b);
        assert!(b.get("response_format").is_some());
    }
}
