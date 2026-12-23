//! OpenAI Chat Completions protocol adapter.
//!
//! Serves OpenAI itself and every vendor or local server that implements the
//! same wire format. Vendor differences go through the account's profile
//! (`profiles/<slug>.rs`): error classification, model-list parsing, price
//! units and request fields; the generic rules here are the fallback.

pub(crate) mod models;
mod stream;

use crate::catalog::{ChatFeatures, ProviderKind};
use crate::effort;
use crate::error::{ProviderError, base_resp_error, classify_body_error};
use crate::http;
use crate::profiles;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use stream::StreamAccumulator;

#[derive(Clone)]
pub struct OpenAiCompatProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    /// OpenAI's newer models reject `max_tokens` and require `max_completion_tokens`.
    use_max_completion_tokens: bool,
    /// Local servers: per-token cost is zero.
    local: bool,
    /// Selects the profile; `None` uses only the generic rules.
    kind: Option<ProviderKind>,
    /// Where the model list is read; `None` is `{base_url}/models`.
    models_url: Option<String>,
    features: ChatFeatures,
}

impl OpenAiCompatProvider {
    pub fn new(client: reqwest::Client, base_url: &str, api_key: Option<String>) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            use_max_completion_tokens: false,
            local: false,
            kind: None,
            models_url: None,
            features: ChatFeatures::FULL,
        }
    }

    pub fn with_max_completion_tokens(mut self, yes: bool) -> Self {
        self.use_max_completion_tokens = yes;
        self
    }

    pub fn local(mut self, yes: bool) -> Self {
        self.local = yes;
        self
    }

    /// Use this provider kind's profile.
    pub fn kind(mut self, kind: ProviderKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Read the model list from this URL instead of `{base_url}/models`.
    pub fn models_url(mut self, url: Option<String>) -> Self {
        self.models_url = url;
        self
    }

    /// What the chat endpoint accepts (GPT4All: text only, no streaming).
    pub fn features(mut self, features: ChatFeatures) -> Self {
        self.features = features;
        self
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(k) => rb.bearer_auth(k),
            None => rb,
        }
    }

    /// Refuse requests this endpoint is known to reject, so the router can
    /// pick another model instead of getting a 400.
    fn check_features(&self, req: &ChatRequest) -> ProviderResult<()> {
        let f = self.features;
        let missing = if !f.tools && req.needs_tools() {
            Some("tool calls")
        } else if !f.images && req.needs_vision() {
            Some("images")
        } else if !f.response_format && req.json_schema.is_some() {
            Some("structured output")
        } else {
            None
        };
        match missing {
            Some(what) => Err(ProviderError::Unsupported(format!(
                "this server does not accept {what}"
            ))),
            None => Ok(()),
        }
    }

    pub(crate) fn encode(&self, req: &ChatRequest, stream: bool) -> Value {
        let mut messages = Vec::new();
        if let Some(sys) = &req.system {
            messages.push(json!({"role": "system", "content": sys}));
        }
        for m in &req.messages {
            match m.role {
                Role::Tool => {
                    for p in &m.content {
                        if let ContentPart::ToolResult {
                            call_id, content, ..
                        } = p
                        {
                            messages.push(json!({"role": "tool", "tool_call_id": call_id, "content": content}));
                        }
                    }
                }
                Role::Assistant => {
                    let text = m.text();
                    let calls: Vec<Value> = m
                        .content
                        .iter()
                        .filter_map(|p| match p {
                            ContentPart::ToolCall {
                                id,
                                name,
                                arguments,
                            } => Some(json!({
                                "id": id, "type": "function",
                                "function": {"name": name, "arguments": arguments.to_string()}
                            })),
                            _ => None,
                        })
                        .collect();
                    let mut msg = json!({"role": "assistant", "content": if text.is_empty() && !calls.is_empty() { Value::Null } else { Value::String(text) }});
                    if !calls.is_empty() {
                        msg["tool_calls"] = Value::Array(calls);
                    }
                    messages.push(msg);
                }
                Role::User => {
                    if m.has_images() {
                        let parts: Vec<Value> = m
                            .content
                            .iter()
                            .filter_map(|p| match p {
                                ContentPart::Text { text } => {
                                    Some(json!({"type": "text", "text": text}))
                                }
                                ContentPart::Image { media_type, data } => Some(json!({
                                    "type": "image_url",
                                    "image_url": {"url": format!("data:{media_type};base64,{data}")}
                                })),
                                _ => None,
                            })
                            .collect();
                        messages.push(json!({"role": "user", "content": parts}));
                    } else {
                        messages.push(json!({"role": "user", "content": m.text()}));
                    }
                }
            }
        }
        let mut body = json!({"model": req.model, "messages": messages});
        if let Some(t) = req.max_tokens {
            let key = if self.use_max_completion_tokens {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            body[key] = json!(t);
        }
        if let Some(t) = req.temperature {
            body["temperature"] = json!(t);
        }
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(
                req.tools
                    .iter()
                    .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input_schema}}))
                    .collect(),
            );
        }
        if let Some(schema) = &req.json_schema {
            body["response_format"] = json!({"type": "json_schema", "json_schema": {"name": "output", "schema": schema, "strict": false}});
        }
        if stream {
            body["stream"] = json!(true);
            body["stream_options"] = json!({"include_usage": true});
        }
        if let Some(e) = req.effort {
            effort::write_openai_style(self.kind, e, &mut body);
        }
        profiles::adjust_request(self.kind, &req.model, &mut body);
        body
    }

    pub(crate) fn decode(v: &Value, fallback_model: &str) -> ProviderResult<ChatResponse> {
        let choice = v["choices"]
            .get(0)
            .ok_or_else(|| ProviderError::Decode("response has no choices".into()))?;
        let msg = &choice["message"];
        let mut content = Vec::new();
        if let Some(t) = msg["content"].as_str().filter(|t| !t.is_empty()) {
            content.push(ContentPart::Text {
                text: t.to_string(),
            });
        }
        if let Some(calls) = msg["tool_calls"].as_array() {
            for c in calls {
                content.push(ContentPart::ToolCall {
                    id: c["id"].as_str().unwrap_or_default().to_string(),
                    name: c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    arguments: parse_args(c["function"]["arguments"].as_str().unwrap_or("{}")),
                });
            }
        }
        Ok(ChatResponse {
            model: v["model"].as_str().unwrap_or(fallback_model).to_string(),
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason: finish_reason(choice["finish_reason"].as_str()),
            usage: usage(&v["usage"]),
        })
    }
}

fn parse_args(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| json!({ "_raw": s }))
}

fn finish_reason(s: Option<&str>) -> StopReason {
    match s {
        Some("stop") => StopReason::EndTurn,
        Some("length") => StopReason::MaxTokens,
        Some("tool_calls") | Some("function_call") => StopReason::ToolUse,
        Some("content_filter") => StopReason::ContentFilter,
        _ => StopReason::Other,
    }
}

/// `prompt_tokens` already includes cached tokens. The cached part is
/// `prompt_tokens_details.cached_tokens` (OpenAI and most compatible hosts)
/// or `prompt_cache_hit_tokens` (DeepSeek). Neither reports cache writes.
fn usage(u: &Value) -> Usage {
    let n = |v: &Value| v.as_u64().map(|n| n.min(u32::MAX as u64) as u32);
    Usage {
        input_tokens: n(&u["prompt_tokens"]),
        output_tokens: n(&u["completion_tokens"]),
        cache_read_tokens: n(&u["prompt_tokens_details"]["cached_tokens"])
            .or_else(|| n(&u["prompt_cache_hit_tokens"])),
        cache_write_tokens: None,
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let url = self
            .models_url
            .clone()
            .unwrap_or_else(|| format!("{}/models", self.base_url));
        let v = http::json(self.kind, self.auth(self.client.get(url))).await?;
        if let Some(parsed) = profiles::parse_models(self.kind, &v) {
            return parsed;
        }
        Ok(models::parse_models(
            &v,
            self.local,
            profiles::price_spec(self.kind),
        ))
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.check_features(req)?;
        let body = self.encode(req, false);
        let v = http::json(
            self.kind,
            self.auth(
                self.client
                    .post(format!("{}/chat/completions", self.base_url))
                    .json(&body),
            ),
        )
        .await?;
        // Errors inside a 200 (GW-5) and MiniMax base_resp (GW-12).
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            return Err(classify_body_error(self.kind, err));
        }
        if let Some(e) = base_resp_error(self.kind, &v) {
            return Err(e);
        }
        Self::decode(&v, &req.model)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        if !self.features.streaming {
            // The server cannot stream: answer in one piece, as a stream.
            let response = self.chat(req).await?;
            let mut events = Vec::new();
            let text = response.text();
            if !text.is_empty() {
                events.push(Ok(StreamEvent::TextDelta { text }));
            }
            events.push(Ok(StreamEvent::Completed { response }));
            return Ok(futures::stream::iter(events).boxed());
        }
        self.check_features(req)?;
        let body = self.encode(req, true);
        let resp = http::send(
            self.kind,
            self.auth(
                self.client
                    .post(format!("{}/chat/completions", self.base_url))
                    .json(&body),
            ),
        )
        .await?;
        Ok(crate::sse::drive(
            resp.bytes_stream(),
            StreamAccumulator::new(self.kind, req.model.clone()),
        ))
    }

    async fn authenticated_get(&self, url: &str) -> ProviderResult<Value> {
        http::json(self.kind, self.auth(self.client.get(url))).await
    }
}

#[cfg(test)]
mod tests;
