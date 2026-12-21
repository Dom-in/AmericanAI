//! Sampling parameters on Claude models (GW-22).
//!
//! Anthropic: "`temperature`, `top_p`, and `top_k` ... are not supported on
//! Claude 4.7 and later models and Claude Mythos Preview, or on any model
//! starting with API version `2026-10-21`. Setting them to a non-default value
//! returns a 400 error"
//! (https://platform.claude.com/docs/en/build-with-claude/working-with-messages,
//! checked 2026-12-18; docs/integrations/providers/anthropic.md "Capabilities").
//!
//! The models endpoint's `capabilities` object (image_input, pdf_input,
//! structured_outputs, thinking, effort, batch, citations, code_execution,
//! server_tools, context_management, async_tools) has no sampling flag, so the
//! documented rule is applied to the model id's version. An id whose version
//! cannot be read keeps its parameters; if the API then rejects them, the
//! request is retried once without them ([`names_rejected_sampling`]).

use crate::error::ProviderError;
use serde_json::Value;

/// Request fields Anthropic calls sampling parameters.
pub(crate) const SAMPLING_FIELDS: [&str; 3] = ["temperature", "top_p", "top_k"];

/// Whether `model` accepts non-default sampling parameters.
pub(crate) fn accepts_sampling(model: &str) -> bool {
    let id = model.to_ascii_lowercase();
    if id.contains("mythos") {
        return false;
    }
    match version(&id) {
        Some((major, minor)) => (major, minor) < (4, 7),
        None => true,
    }
}

/// `(major, minor)` from ids such as `claude-opus-4-7`, `claude-sonnet-4-5-20250929`,
/// `claude-3-5-sonnet-20241022`, `claude-opus-4-20250514` or `claude-fable-5`.
/// Eight-digit date stamps are not minor versions.
pub(crate) fn version(id: &str) -> Option<(u32, u32)> {
    let id = id.rsplit('/').next()?; // tolerate "anthropic/claude-..." forms
    let id = id.strip_prefix("claude-")?;
    let mut parts = id.split(['-', '.', '@']);
    let major = parts
        .by_ref()
        .find_map(|p| p.parse::<u32>().ok().filter(|n| *n < 100))?;
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .filter(|n| *n < 100)
        .unwrap_or(0);
    Some((major, minor))
}

/// Remove sampling fields from a request body. Returns whether any was present.
pub(crate) fn strip(body: &mut Value) -> bool {
    let Some(obj) = body.as_object_mut() else {
        return false;
    };
    let mut removed = false;
    for f in SAMPLING_FIELDS {
        removed |= obj.remove(f).is_some();
    }
    removed
}

/// Whether a 400 says the request's sampling parameter is not accepted.
pub(crate) fn names_rejected_sampling(e: &ProviderError, body: &Value) -> bool {
    let msg = e.to_string().to_ascii_lowercase();
    e.class() == crate::error::FailureClass::Fatal
        && SAMPLING_FIELDS
            .iter()
            .any(|f| body.get(*f).is_some() && msg.contains(f))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_versions_from_model_ids() {
        assert_eq!(version("claude-opus-4-7"), Some((4, 7)));
        assert_eq!(version("claude-sonnet-4-5-20250929"), Some((4, 5)));
        assert_eq!(version("claude-3-5-sonnet-20241022"), Some((3, 5)));
        assert_eq!(version("claude-3-opus-20240229"), Some((3, 0)));
        assert_eq!(version("claude-opus-4-20250514"), Some((4, 0)));
        assert_eq!(version("claude-fable-5"), Some((5, 0)));
        assert_eq!(version("claude-test"), None);
    }

    #[test]
    fn documented_rule() {
        for m in [
            "claude-opus-4-7",
            "claude-sonnet-4-8-20261001",
            "claude-fable-5",
            "claude-mythos-preview",
            "claude-opus-5-1",
        ] {
            assert!(!accepts_sampling(m), "{m}");
        }
        for m in [
            "claude-sonnet-4-5-20250929",
            "claude-opus-4-1",
            "claude-3-5-haiku-20241022",
            "claude-test",
            "my-proxy-model",
        ] {
            assert!(accepts_sampling(m), "{m}");
        }
    }

    #[test]
    fn recognises_a_rejected_sampling_parameter() {
        let body = json!({"model": "m", "temperature": 0.2});
        let e = ProviderError::from_http(
            400,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"temperature is not supported for this model"}}"#,
            None,
        );
        assert!(names_rejected_sampling(&e, &body));
        let other = ProviderError::from_http(400, "messages: field required", None);
        assert!(!names_rejected_sampling(&other, &body));
        assert!(!names_rejected_sampling(&e, &json!({"model": "m"})));
        let mut b = body.clone();
        assert!(strip(&mut b));
        assert!(b.get("temperature").is_none());
    }
}
