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

pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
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
    fn strips_unsupported_fields() {
        let mut b = json!({"model": "m", "tool_choice": "auto", "n": 2, "messages": []});
        adjust_request("m", &mut b);
        assert!(b.get("tool_choice").is_none() && b.get("n").is_none());
    }
}
