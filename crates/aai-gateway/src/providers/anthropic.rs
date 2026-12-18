//! Anthropic Messages API adapter.

use crate::error::ProviderError;
use crate::http;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::sse::sse_events;
use crate::types::*;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};

const API_VERSION: &str = "2023-06-01";
/// Anthropic requires max_tokens; used when the caller sets none.
const DEFAULT_MAX_TOKENS: u32 = 8192;

#[derive(Clone)]
pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl AnthropicProvider {
    pub fn new(client: reqwest::Client, base_url: &str, api_key: String) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
        }
    }

    fn req(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        rb.header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
    }

    pub(crate) fn encode(req: &ChatRequest, stream: bool) -> Value {
        // Anthropic needs strictly alternating user/assistant turns; tool results
        // travel inside user turns. Merge adjacent same-role messages.
        let mut out: Vec<(String, Vec<Value>)> = Vec::new();
        for m in &req.messages {
            let role = if m.role == Role::Assistant {
                "assistant"
            } else {
                "user"
            };
            let blocks: Vec<Value> = m
                .content
                .iter()
                .map(|p| match p {
                    ContentPart::Text { text } => json!({"type": "text", "text": text}),
                    ContentPart::Image { media_type, data } => {
                        json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}})
                    }
                    ContentPart::ToolCall { id, name, arguments } => json!({"type": "tool_use", "id": id, "name": name, "input": arguments}),
                    ContentPart::ToolResult { call_id, content, is_error } => {
                        json!({"type": "tool_result", "tool_use_id": call_id, "content": content, "is_error": is_error})
                    }
                })
                .collect();
            match out.last_mut() {
                Some((r, b)) if r == role => b.extend(blocks),
                _ => out.push((role.to_string(), blocks)),
            }
        }
        let messages: Vec<Value> = out
            .into_iter()
            .map(|(r, b)| json!({"role": r, "content": b}))
            .collect();

        let mut system = req.system.clone().unwrap_or_default();
        if let Some(schema) = &req.json_schema {
            // Portable fallback: instruct JSON output; callers validate the result.
            system.push_str(&format!(
                "\n\nRespond with only a JSON value matching this JSON Schema:\n{schema}"
            ));
        }
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
            "messages": messages,
        });
        if !system.trim().is_empty() {
            body["system"] = json!(system.trim());
        }
        if let Some(t) = req.temperature {
            body["temperature"] = json!(t);
        }
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(
                req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.input_schema})).collect(),
            );
        }
        if stream {
            body["stream"] = json!(true);
        }
        body
    }

    pub(crate) fn decode(v: &Value) -> ProviderResult<ChatResponse> {
        let blocks = v["content"]
            .as_array()
            .ok_or_else(|| ProviderError::Decode("missing content".into()))?;
        let content = blocks
            .iter()
            .filter_map(|b| match b["type"].as_str()? {
                "text" => Some(ContentPart::Text {
                    text: b["text"].as_str()?.to_string(),
                }),
                "tool_use" => Some(ContentPart::ToolCall {
                    id: b["id"].as_str()?.to_string(),
                    name: b["name"].as_str()?.to_string(),
                    arguments: b["input"].clone(),
                }),
                _ => None,
            })
            .collect();
        Ok(ChatResponse {
            model: v["model"].as_str().unwrap_or_default().to_string(),
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason: stop_reason(v["stop_reason"].as_str()),
            usage: Usage {
                input_tokens: v["usage"]["input_tokens"].as_u64().map(|n| n as u32),
                output_tokens: v["usage"]["output_tokens"].as_u64().map(|n| n as u32),
            },
        })
    }

    pub(crate) fn parse_models(v: &Value) -> Vec<ModelInfo> {
        let empty = vec![];
        v["data"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|m| {
                let mut info = ModelInfo::basic(m["id"].as_str()?);
                if let Some(n) = m["display_name"].as_str() {
                    info.display_name = n.to_string();
                }
                info.context_window = m["max_input_tokens"].as_u64().map(|n| n as u32);
                info.max_output_tokens = m["max_tokens"].as_u64().map(|n| n as u32);
                info.capabilities.streaming = Support::Yes;
                // Tool use is part of the Messages API for all current models.
                info.capabilities.tools = Support::Yes;
                let caps = &m["capabilities"];
                if let Some(b) = caps["image_input"]["supported"].as_bool() {
                    info.capabilities.vision = Support::from_bool(b);
                }
                if let Some(b) = caps["thinking"]["supported"].as_bool() {
                    info.capabilities.reasoning = Support::from_bool(b);
                }
                if let Some(b) = caps["structured_outputs"]["supported"].as_bool() {
                    info.capabilities.structured_output = Support::from_bool(b);
                }
                info.details = m.clone();
                Some(info)
            })
            .collect()
    }
}

fn stop_reason(s: Option<&str>) -> StopReason {
    match s {
        Some("end_turn") | Some("stop_sequence") => StopReason::EndTurn,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("tool_use") => StopReason::ToolUse,
        Some("refusal") => StopReason::ContentFilter,
        _ => StopReason::Other,
    }
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let v = http::json(
            self.req(
                self.client
                    .get(format!("{}/v1/models?limit=1000", self.base_url)),
            ),
        )
        .await?;
        Ok(Self::parse_models(&v))
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let v = http::json(
            self.req(
                self.client
                    .post(format!("{}/v1/messages", self.base_url))
                    .json(&Self::encode(req, false)),
            ),
        )
        .await?;
        Self::decode(&v)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let resp = http::send(
            self.req(
                self.client
                    .post(format!("{}/v1/messages", self.base_url))
                    .json(&Self::encode(req, true)),
            ),
        )
        .await?;
        let mut acc = Accumulator::new(req.model.clone());
        Ok(sse_events(resp.bytes_stream())
            .map(move |ev| match ev {
                Err(e) => vec![Err(e)],
                Ok(ev) => acc.feed(&ev.data),
            })
            .flat_map(futures::stream::iter)
            .boxed())
    }
}

enum Block {
    Text(String),
    Tool {
        id: String,
        name: String,
        json: String,
    },
}

struct Accumulator {
    model: String,
    blocks: Vec<Block>,
    usage: Usage,
    stop: StopReason,
    done: bool,
}

impl Accumulator {
    fn new(model: String) -> Self {
        Self {
            model,
            blocks: vec![],
            usage: Usage::default(),
            stop: StopReason::Other,
            done: false,
        }
    }

    fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => return vec![Err(ProviderError::Decode(format!("stream event: {e}")))],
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
                return vec![Err(ProviderError::from_http(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_tool_results_into_user_turns() {
        let req = ChatRequest {
            model: "claude".into(),
            messages: vec![
                Message::user("q"),
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: "t".into(),
                        name: "f".into(),
                        arguments: json!({}),
                    }],
                },
                Message::tool_result("t", "r1", false),
                Message::user("and?"),
            ],
            ..Default::default()
        };
        let b = AnthropicProvider::encode(&req, false);
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(
            msgs.len(),
            3,
            "tool result and following user text merge into one user turn"
        );
        assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
        assert_eq!(msgs[2]["content"][1]["text"], "and?");
        assert_eq!(b["max_tokens"], DEFAULT_MAX_TOKENS);
    }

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
