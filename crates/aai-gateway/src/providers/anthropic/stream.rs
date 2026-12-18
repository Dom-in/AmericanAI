//! Assembles Anthropic stream events into a final response.

use super::stop_reason;
use crate::catalog::ProviderKind;
use crate::error::{ProviderError, classify};
use crate::provider::ProviderResult;
use crate::types::*;
use serde_json::{Value, json};

enum Block {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
    },
}

pub(crate) struct Accumulator {
    model: String,
    blocks: Vec<Block>,
    usage: Usage,
    stop: StopReason,
    done: bool,
}

impl Accumulator {
    pub(crate) fn new(model: String) -> Self {
        Self {
            model,
            blocks: vec![],
            usage: Usage::default(),
            stop: StopReason::Other,
            done: false,
        }
    }

    pub(crate) fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                self.done = true;
                return vec![Err(ProviderError::Decode(format!("stream event: {e}")))];
            }
        };
        match v["type"].as_str().unwrap_or_default() {
            "message_start" => {
                if let Some(m) = v["message"]["model"].as_str() {
                    self.model = m.to_string();
                }
                self.usage.input_tokens = v["message"]["usage"]["input_tokens"]
                    .as_u64()
                    .map(|n| n as u32);
            }
            "content_block_start" => {
                let b = &v["content_block"];
                self.blocks.push(match b["type"].as_str() {
                    Some("tool_use") => Block::Tool {
                        id: b["id"].as_str().unwrap_or_default().into(),
                        name: b["name"].as_str().unwrap_or_default().into(),
                        json: String::new(),
                    },
                    _ => Block::Text(String::new()),
                });
            }
            "content_block_delta" => {
                let d = &v["delta"];
                match (d["type"].as_str(), self.blocks.last_mut()) {
                    (Some("text_delta"), Some(Block::Text(t))) => {
                        let s = d["text"].as_str().unwrap_or_default();
                        t.push_str(s);
                        return vec![Ok(StreamEvent::TextDelta {
                            text: s.to_string(),
                        })];
                    }
                    (Some("input_json_delta"), Some(Block::Tool { json, .. })) => {
                        json.push_str(d["partial_json"].as_str().unwrap_or_default())
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                self.stop = stop_reason(v["delta"]["stop_reason"].as_str());
                if let Some(n) = v["usage"]["output_tokens"].as_u64() {
                    self.usage.output_tokens = Some(n as u32);
                }
            }
            "message_stop" => {
                self.done = true;
                let content = self
                    .blocks
                    .drain(..)
                    .filter_map(|b| match b {
                        Block::Text(t) if t.is_empty() => None,
                        Block::Text(text) => Some(ContentPart::Text { text }),
                        Block::Tool { id, name, json } => Some(ContentPart::ToolCall {
                            id,
                            name,
                            arguments: if json.is_empty() {
                                json!({})
                            } else {
                                serde_json::from_str(&json).unwrap_or(json!({"_raw": json}))
                            },
                        }),
                    })
                    .collect();
                return vec![Ok(StreamEvent::Completed {
                    response: ChatResponse {
                        model: self.model.clone(),
                        message: Message {
                            role: Role::Assistant,
                            content,
                        },
                        stop_reason: self.stop,
                        usage: self.usage,
                    },
                })];
            }
            "error" => {
                self.done = true;
                let kind = v["error"]["type"].as_str().unwrap_or_default();
                let status = match kind {
                    "overloaded_error" => 529,
                    "rate_limit_error" => 429,
                    _ => 500,
                };
                return vec![Err(classify(
                    Some(ProviderKind::Anthropic),
                    status,
                    &v["error"].to_string(),
                    None,
                ))];
            }
            _ => {}
        }
        vec![]
    }
}

impl crate::sse::Feed for Accumulator {
    fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        Accumulator::feed(self, data)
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

    #[test]
    fn stream_accumulates_text_and_tool_input() {
        let mut a = Accumulator::new("m".into());
        for e in [
            r#"{"type":"message_start","message":{"model":"claude-x","usage":{"input_tokens":12}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tu","name":"f","input":{}}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"a\":"}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"2}"}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7}}"#,
        ] {
            a.feed(e);
        }
        let out = a.feed(r#"{"type":"message_stop"}"#);
        let StreamEvent::Completed { response } = out[0].clone().unwrap() else {
            panic!()
        };
        assert_eq!(response.model, "claude-x");
        assert_eq!(response.text(), "Hi");
        assert_eq!(response.tool_calls().next().unwrap().2["a"], 2);
        assert_eq!(
            response.usage,
            Usage {
                input_tokens: Some(12),
                output_tokens: Some(7)
            }
        );
    }

    #[test]
    fn overloaded_stream_error_is_transient() {
        let mut a = Accumulator::new("m".into());
        let out = a
            .feed(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#);
        let err = out[0].clone().unwrap_err();
        assert_eq!(err.class(), crate::error::FailureClass::Transient);
    }
}
