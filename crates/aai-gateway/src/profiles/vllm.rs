//! vLLM profile. Facts: docs/integrations/providers/vllm.md.

use super::local_common::out_of_memory;
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::{ProviderError, truncate};
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// No prices; self-hosted (vllm.md "Pricing").
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// vllm.md integration table.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    // Tool choice without `--enable-auto-tool-choice` / `--tool-call-parser`
    // returns 400 [S5]; another model may support tools. HEURISTIC: the exact
    // message is not documented, so match the flag names.
    if status == 400 {
        let lower = body.to_ascii_lowercase();
        if [
            "tool-call-parser",
            "tool_call_parser",
            "auto-tool-choice",
            "auto_tool_choice",
        ]
        .iter()
        .any(|n| lower.contains(n))
        {
            return Some(ProviderError::Unsupported(format!(
                "server not started with tool calling: {}",
                truncate(body, 400)
            )));
        }
    }
    // Out of memory: "only if the body says so" (GW-16 heuristic).
    out_of_memory(status, body)
}

/// `/v1/models` entries carry `max_model_len`, which the generic parser
/// already reads (vllm.md "Adapter"); every listed model is loaded.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// Nothing in the request needs rewriting (vllm.md "OpenAI compatibility").
/// The reasoning difference is on the response side: see [`reasoning_text`].
pub fn adjust_request(_model: &str, _body: &mut Value) {}

/// Reasoning text of a response `message` or stream `delta`. vLLM now uses
/// `reasoning` ("`reasoning` used to be called `reasoning_content`", [S6]);
/// `reasoning_content` is the fallback for older vLLM and is the field
/// llama.cpp and LocalAI use (vllm.md "Adapter").
pub fn reasoning_text(message: &Value) -> Option<&str> {
    message["reasoning"]
        .as_str()
        .or_else(|| message["reasoning_content"].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    #[test]
    fn tool_parser_error_is_model_incompatible() {
        let e = classify(
            400,
            "\"auto\" tool choice requires --enable-auto-tool-choice and --tool-call-parser",
            None,
        )
        .unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert!(classify(400, "bad field", None).is_none());
    }

    #[test]
    fn reads_reasoning_then_reasoning_content() {
        assert_eq!(reasoning_text(&json!({"reasoning": "a"})), Some("a"));
        assert_eq!(
            reasoning_text(&json!({"reasoning_content": "b"})),
            Some("b")
        );
        assert_eq!(reasoning_text(&json!({"content": "c"})), None);
    }
}
