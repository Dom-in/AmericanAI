//! Assembles OpenAI-style streamed deltas into a final response.

use super::{finish_reason, parse_args, usage};
use crate::catalog::ProviderKind;
use crate::error::{base_resp_error, classify_body_error};
use crate::provider::ProviderResult;
use crate::types::*;
use serde_json::Value;

/// Assembles streamed deltas (text and fragmented tool calls) into a final response.
pub(crate) struct StreamAccumulator {
    kind: Option<ProviderKind>,
    model: String,
    text: String,
    calls: Vec<(String, String, String)>, // (id, name, args json fragments)
    stop: StopReason,
    usage: Usage,
    /// Finished: `[DONE]` seen, or an error was emitted.
    pub(crate) done: bool,
}

impl StreamAccumulator {
    pub(crate) fn new(kind: Option<ProviderKind>, model: String) -> Self {
        Self {
            kind,
            model,
            text: String::new(),
            calls: Vec::new(),
            stop: StopReason::Other,
            usage: Usage::default(),
            done: false,
        }
    }

    pub(crate) fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return vec![Ok(self.finish())];
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                self.done = true;
                return vec![Err(crate::error::ProviderError::Decode(format!(
                    "stream chunk: {e}"
                )))];
            }
        };
        // Errors inside the stream (GW-5) and MiniMax base_resp (GW-12).
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            self.done = true;
            return vec![Err(classify_body_error(self.kind, err))];
        }
        if let Some(e) = base_resp_error(self.kind, &v) {
            self.done = true;
            return vec![Err(e)];
        }
        if let Some(m) = v["model"].as_str() {
            self.model = m.to_string();
        }
        if !v["usage"].is_null() {
            self.usage = usage(&v["usage"]);
        }
        let mut out = Vec::new();
        if let Some(choice) = v["choices"].get(0) {
            let d = &choice["delta"];
            if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
                self.text.push_str(t);
                out.push(Ok(StreamEvent::TextDelta {
                    text: t.to_string(),
                }));
            }
            if let Some(calls) = d["tool_calls"].as_array() {
                for c in calls {
                    let idx = c["index"].as_u64().unwrap_or(self.calls.len() as u64) as usize;
                    while self.calls.len() <= idx {
                        self.calls.push(Default::default());
                    }
                    let slot = &mut self.calls[idx];
                    if let Some(id) = c["id"].as_str() {
                        slot.0 = id.to_string();
                    }
                    if let Some(n) = c["function"]["name"].as_str() {
                        slot.1.push_str(n);
                    }
                    if let Some(a) = c["function"]["arguments"].as_str() {
                        slot.2.push_str(a);
                    }
                }
            }
            if let Some(r) = choice["finish_reason"].as_str() {
                self.stop = finish_reason(Some(r));
            }
        }
        out
    }

    fn finish(&mut self) -> StreamEvent {
        let mut content = Vec::new();
        if !self.text.is_empty() {
            content.push(ContentPart::Text {
                text: std::mem::take(&mut self.text),
            });
        }
        for (id, name, args) in self.calls.drain(..) {
            content.push(ContentPart::ToolCall {
                id,
                name,
                arguments: parse_args(if args.is_empty() { "{}" } else { &args }),
            });
        }
        StreamEvent::Completed {
            response: ChatResponse {
                model: self.model.clone(),
                message: Message {
                    role: Role::Assistant,
                    content,
                },
                stop_reason: self.stop,
                usage: self.usage,
            },
        }
    }
}

impl crate::sse::Feed for StreamAccumulator {
    fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        StreamAccumulator::feed(self, data)
    }
    fn finished(&self) -> bool {
        self.done
    }
    fn fail(&mut self) {
        self.done = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ProviderError;

    #[test]
    fn assembles_fragmented_tool_calls() {
        let mut a = StreamAccumulator::new(None, "m".into());
        a.feed(r#"{"choices":[{"delta":{"content":"Hel"}}]}"#);
        a.feed(r#"{"choices":[{"delta":{"content":"lo"}}]}"#);
        a.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"se","arguments":"{\"q\":"}}]}}]}"#);
        a.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"arch","arguments":"\"rust\"}"}}]},"finish_reason":"tool_calls"}]}"#);
        a.feed(r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":4}}"#);
        let out = a.feed("[DONE]");
        let StreamEvent::Completed { response } = out[0].clone().unwrap() else {
            panic!()
        };
        assert_eq!(response.text(), "Hello");
        let (id, name, args) = response.tool_calls().next().unwrap();
        assert_eq!((id, name), ("c1", "search"));
        assert_eq!(args["q"], "rust");
        assert_eq!(response.usage.output_tokens, Some(4));
        assert_eq!(response.stop_reason, StopReason::ToolUse);
    }

    /// GW-5: an error chunk carries its own code; it is not always a 500.
    #[test]
    fn error_chunks_are_classified_by_code() {
        let mut a = StreamAccumulator::new(None, "m".into());
        let out = a.feed(r#"{"error":{"code":402,"message":"Insufficient credits"}}"#);
        assert!(matches!(out[0], Err(ProviderError::QuotaExhausted(_))));
        assert!(a.done);
    }

    /// GW-12: base_resp with a non-zero status is a failure even in a 200 stream.
    #[test]
    fn base_resp_errors_fail_the_stream() {
        let mut a = StreamAccumulator::new(None, "m".into());
        let out = a.feed(r#"{"base_resp":{"status_code":1004,"status_msg":"auth failed"}}"#);
        assert!(out[0].is_err());
        let mut ok = StreamAccumulator::new(None, "m".into());
        let out =
            ok.feed(r#"{"choices":[{"delta":{"content":"x"}}],"base_resp":{"status_code":0}}"#);
        assert!(out[0].is_ok());
    }
}
