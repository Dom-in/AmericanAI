//! GPT4All profile. Facts: docs/integrations/providers/gpt4all.md (which
//! reads the server source, [S2], where the prose docs are silent).

use super::local_common::local_pricing;
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::{ProviderError, truncate};
use crate::types::{ModelInfo, Support};
use serde_json::Value;
use std::time::Duration;

/// No prices; local only (gpt4all.md "Pricing").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// gpt4all.md integration table.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // A model that fails to load (incl. out of memory) returns 500 with no
        // body; the cause cannot be read and retrying the same model rarely
        // helps → ModelIncompatible.
        500 => Some(ProviderError::Unsupported(format!(
            "GPT4All could not load the model: {}",
            truncate(body, 400)
        ))),
        // Streaming/tools/... → 400 "... is not supported"; another provider
        // can serve the request.
        400 if body.to_ascii_lowercase().contains("is not supported") => {
            Some(ProviderError::Unsupported(truncate(body, 400)))
        }
        _ => None,
    }
}

/// `/v1/models` gives ids only; capabilities are fixed by the server (GW-20,
/// gpt4all.md "Capabilities"): no streaming, tools, vision, structured
/// output or embeddings.
pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    let out = items
        .iter()
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            info.pricing = Some(local_pricing());
            let c = &mut info.capabilities;
            c.streaming = Support::No;
            c.tools = Support::No;
            c.vision = Support::No;
            c.structured_output = Support::No;
            c.embeddings = Support::No;
            Some(info)
        })
        .collect();
    Some(Ok(out))
}

/// GW-20: the server rejects these fields with 400 and needs string message
/// content (gpt4all.md "OpenAI compatibility"). Images and tool calls are
/// dropped; text parts are joined.
pub fn adjust_request(_model: &str, body: &mut Value) {
    let Some(o) = body.as_object_mut() else {
        return;
    };
    for k in [
        "stream",
        "stream_options",
        "stop",
        "seed",
        "frequency_penalty",
        "presence_penalty",
        "logit_bias",
        "logprobs",
        "response_format",
        "tools",
        "tool_choice",
        "functions",
        "function_call",
    ] {
        o.remove(k);
    }
    let Some(messages) = o.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for m in messages {
        let text = match &m["content"] {
            Value::String(_) => continue,
            Value::Array(parts) => parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join(""),
            _ => String::new(),
        };
        m["content"] = Value::String(text);
        if let Some(mo) = m.as_object_mut() {
            mo.remove("tool_calls");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn strips_unsupported_fields_and_flattens_content() {
        let mut b = json!({"model": "m", "stream": true, "stream_options": {}, "tools": [],
        "response_format": {}, "messages": [
            {"role": "user", "content": [{"type": "text", "text": "hi"},
                {"type": "image_url", "image_url": {"url": "data:"}}]},
            {"role": "assistant", "content": null, "tool_calls": []}
        ]});
        adjust_request("m", &mut b);
        for k in ["stream", "stream_options", "tools", "response_format"] {
            assert!(b.get(k).is_none(), "{k} kept");
        }
        assert_eq!(b["messages"][0]["content"], "hi");
        assert_eq!(b["messages"][1]["content"], "");
        assert!(b["messages"][1].get("tool_calls").is_none());
    }

    #[test]
    fn classifies_and_marks_capabilities() {
        assert_eq!(
            classify(500, "", None).unwrap().class(),
            FailureClass::ModelIncompatible
        );
        assert_eq!(
            classify(400, "'stream' is not supported", None)
                .unwrap()
                .class(),
            FailureClass::ModelIncompatible
        );
        let ms = parse_models(&json!({"data": [{"id": "Llama 3", "owned_by": "humanity"}]}))
            .unwrap()
            .unwrap();
        assert_eq!(ms[0].capabilities.streaming, Support::No);
        assert_eq!(ms[0].capabilities.tools, Support::No);
    }
}
