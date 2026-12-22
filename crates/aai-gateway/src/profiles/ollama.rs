//! Ollama profile. Facts: docs/integrations/providers/ollama.md.

use super::local_common::{local_pricing, out_of_memory};
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::{ProviderError, truncate};
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// `/api/tags` carries no prices. Local models are priced as local in
/// `parse_models`; cloud models have no documented price (ollama.md
/// "Pricing and free tier"), so the unit is unknown.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Words of Ollama's tool-call parsers when a model's call cannot be read
/// (`model/parsers`: the Qwen 3 parser's "failed to parse JSON" and "empty
/// function name", the XML parser's "XML syntax error"), and "tool call" for
/// the other parsers' messages.
const TOOL_CALL_PARSE: &[&str] = &[
    "tool call",
    "failed to parse json",
    "empty function name",
    "xml syntax error",
];

pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    let lower = body.to_ascii_lowercase();
    // Tools sent to a model without the `tools` capability: 400 "<model> does
    // not support tools" (ollama.md "Tool use errors"). Another model may
    // serve; this one never will, so it is not an invalid request.
    if status == 400 && lower.contains("does not support tools") {
        return Some(ProviderError::no_tool_support(truncate(body, 400)));
    }
    // HEURISTIC (ollama.md "Tool use errors"): the model's tool call could not
    // be parsed. Ollama answers 500 with the parser's own words, which are
    // not documented. Asking again may give a readable call.
    if (500..=599).contains(&status) && TOOL_CALL_PARSE.iter().any(|n| lower.contains(n)) {
        return Some(ProviderError::tool_call_unreadable(truncate(body, 400)));
    }
    // GW-18: "402 Payment Required" = cloud model credit depleted
    // (ollama.md integration table, [S4]).
    if status == 402 {
        return Some(ProviderError::QuotaExhausted(truncate(body, 400)));
    }
    // GW-16 heuristic: generic errors are 500 `{"error": "..."}` (ollama.md
    // "Out of memory" row).
    out_of_memory(status, body)
}

/// Parse `GET /api/tags` (ollama.md "Model discovery": `models[]` with `name`,
/// `size`, `details`; cloud entries carry `remote_model` and `remote_host`).
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let Some(models) = json["models"].as_array() else {
        return Some(Err(ProviderError::Decode(
            "Ollama /api/tags answer has no `models` list".into(),
        )));
    };
    let mut out = Vec::new();
    for m in models {
        let Some(name) = m["name"].as_str() else {
            continue;
        };
        let mut info = ModelInfo::basic(name);
        info.size_bytes = m["size"].as_u64();
        // Streaming: NDJSON native, SSE on /v1 (ollama.md capabilities table).
        info.capabilities.streaming = Support::Yes;
        let mut details = match &m["details"] {
            Value::Object(o) => Value::Object(o.clone()),
            _ => Value::Object(Default::default()),
        };
        // GW-18: a cloud model is not free and its price is not documented:
        // pricing stays None (never zero) and the entry is flagged.
        let remote = m.get("remote_model").is_some_and(|v| !v.is_null());
        if remote {
            details["remote"] = Value::Bool(true);
            details["remote_model"] = m["remote_model"].clone();
            details["remote_host"] = m["remote_host"].clone();
        } else {
            info.pricing = Some(local_pricing());
        }
        info.details = details;
        out.push(info);
    }
    Some(Ok(out))
}

/// `/v1/chat/completions` does not support `tool_choice`, `logit_bias`,
/// `user`, `n` (ollama.md "OpenAI compatibility", [S3]).
pub fn adjust_request(_model: &str, body: &mut Value) {
    if let Some(o) = body.as_object_mut() {
        for k in ["tool_choice", "logit_bias", "user", "n"] {
            o.remove(k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use crate::types::InfoSource;
    use serde_json::json;

    #[test]
    fn cloud_models_are_not_priced_as_local() {
        let v = json!({"models": [
            {"name": "qwen3:8b", "size": 5, "details": {"quantization_level": "Q4_K_M"}},
            {"name": "gpt-oss:120b-cloud", "remote_model": "gpt-oss:120b", "remote_host": "https://ollama.com:443"}
        ]});
        let ms = parse_models(&v).unwrap().unwrap();
        assert_eq!(ms[0].pricing.as_ref().unwrap().source, InfoSource::Local);
        assert_eq!(ms[0].details["quantization_level"], "Q4_K_M");
        assert!(ms[1].pricing.is_none());
        assert_eq!(ms[1].details["remote"], true);
        assert!(parse_models(&json!({"data": []})).unwrap().is_err());
    }

    #[test]
    fn classifies_quota_and_memory() {
        let e = classify(402, "required usage credits are depleted", None).unwrap();
        assert_eq!(e.class(), FailureClass::AccountUnavailable);
        let e = classify(
            500,
            r#"{"error":"model requires more system memory"}"#,
            None,
        )
        .unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert!(classify(503, "queue full", None).is_none());
    }

    #[test]
    fn tool_failures_are_the_model_s_not_the_request_s() {
        // What /v1/chat/completions answers when tools go to a model without them.
        let body = r#"{"error":{"message":"registry.ollama.ai/library/gemma3:4b does not support tools","type":"invalid_request_error","param":null,"code":null}}"#;
        let e = classify(400, body, None).unwrap();
        assert!(e.is_no_tool_support(), "{e}");
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert_eq!(e.code(), "no_tool_support");
        // A call the model wrote that Ollama's parser could not read.
        for msg in [
            "XML syntax error on line 1: unexpected EOF",
            "failed to parse JSON: unexpected end of JSON input",
        ] {
            let body = json!({"error": {"message": msg, "type": "api_error"}}).to_string();
            let e = classify(500, &body, None).unwrap();
            assert!(e.is_tool_call_unreadable(), "{msg}");
            // Not the account's fault: it must not count against its health.
            assert_eq!(e.class(), FailureClass::ModelIncompatible);
            assert_eq!(e.code(), "tool_call_unreadable");
        }
        // Other 400s stay invalid requests; other 500s stay server faults.
        assert!(classify(400, "bad field", None).is_none());
        assert!(classify(500, "llama runner process has terminated", None).is_none());
    }

    #[test]
    fn strips_unsupported_fields() {
        let mut b = json!({"model": "m", "tool_choice": "auto", "n": 2, "messages": []});
        adjust_request("m", &mut b);
        assert!(b.get("tool_choice").is_none() && b.get("n").is_none());
    }
}
