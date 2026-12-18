//! OpenAI Chat Completions protocol adapter.
//!
//! Serves OpenAI itself and every vendor or local server that implements the
//! same wire format. Vendor differences (model-list shape, pricing fields,
//! `max_completion_tokens`) are handled defensively here rather than leaking upward.

use crate::error::ProviderError;
use crate::http;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::sse::sse_events;
use crate::types::*;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};

#[derive(Clone)]
pub struct OpenAiCompatProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    /// OpenAI's newer models reject `max_tokens` and require `max_completion_tokens`.
    use_max_completion_tokens: bool,
    /// Local servers: per-token cost is zero.
    local: bool,
}

impl OpenAiCompatProvider {
    pub fn new(client: reqwest::Client, base_url: &str, api_key: Option<String>) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            use_max_completion_tokens: false,
            local: false,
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

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(k) => rb.bearer_auth(k),
            None => rb,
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

    pub(crate) fn parse_models(v: &Value, local: bool) -> Vec<ModelInfo> {
        // Most servers return {"data": [...]}; Together returns a bare array.
        let empty = Vec::new();
        let items = v["data"]
            .as_array()
            .or_else(|| v.as_array())
            .unwrap_or(&empty);
        items.iter().filter_map(|m| parse_model(m, local)).collect()
    }
}

fn parse_model(m: &Value, local: bool) -> Option<ModelInfo> {
    let id = m["id"].as_str()?.to_string();
    let mut info = ModelInfo::basic(&id);
    if let Some(n) = m["name"].as_str().or(m["display_name"].as_str()) {
        info.display_name = n.to_string();
    }
    // Context window: OpenRouter/Together `context_length`, Groq `context_window`, others `max_model_len` (vLLM).
    info.context_window = ["context_length", "context_window", "max_model_len"]
        .iter()
        .find_map(|k| m[*k].as_u64())
        .or_else(|| m["top_provider"]["context_length"].as_u64())
        .map(|n| n as u32);
    info.max_output_tokens = m["top_provider"]["max_completion_tokens"]
        .as_u64()
        .map(|n| n as u32);

    // OpenRouter: USD per token as strings. Together: USD per million tokens as numbers.
    let p = &m["pricing"];
    if let (Some(i), Some(o)) = (num(&p["prompt"]), num(&p["completion"])) {
        info.pricing = Some(Pricing {
            input_per_mtok: i * 1e6,
            output_per_mtok: o * 1e6,
            source: InfoSource::Provider,
        });
    } else if let (Some(i), Some(o)) = (num(&p["input"]), num(&p["output"])) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    }
    if local {
        info.pricing = Some(Pricing {
            input_per_mtok: 0.0,
            output_per_mtok: 0.0,
            source: InfoSource::Local,
        });
    }

    // Capabilities, where reported (OpenRouter).
    if let Some(params) = m["supported_parameters"].as_array() {
        let has = |s: &str| params.iter().any(|p| p.as_str() == Some(s));
        info.capabilities.tools = Support::from_bool(has("tools"));
        info.capabilities.structured_output =
            Support::from_bool(has("structured_outputs") || has("response_format"));
        info.capabilities.reasoning =
            Support::from_bool(has("reasoning") || has("include_reasoning"));
    }
    if let Some(mods) = m["architecture"]["input_modalities"].as_array() {
        info.capabilities.vision =
            Support::from_bool(mods.iter().any(|x| x.as_str() == Some("image")));
        info.capabilities.audio_input =
            Support::from_bool(mods.iter().any(|x| x.as_str() == Some("audio")));
    }
    info.capabilities.streaming = Support::Yes; // part of the protocol
    if id.contains("embed") {
        info.capabilities.embeddings = Support::Yes;
    }
    info.details = m.clone();
    Some(info)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n: &f64| *n >= 0.0)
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

fn usage(u: &Value) -> Usage {
    Usage {
        input_tokens: u["prompt_tokens"].as_u64().map(|n| n as u32),
        output_tokens: u["completion_tokens"].as_u64().map(|n| n as u32),
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let v = http::json(self.auth(self.client.get(format!("{}/models", self.base_url)))).await?;
        Ok(Self::parse_models(&v, self.local))
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let body = self.encode(req, false);
        let v = http::json(
            self.auth(
                self.client
                    .post(format!("{}/chat/completions", self.base_url))
                    .json(&body),
            ),
        )
        .await?;
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            return Err(ProviderError::from_http(500, &err.to_string(), None));
        }
        Self::decode(&v, &req.model)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let body = self.encode(req, true);
        let resp = http::send(
            self.auth(
                self.client
                    .post(format!("{}/chat/completions", self.base_url))
                    .json(&body),
            ),
        )
        .await?;
        let model = req.model.clone();
        let events = sse_events(resp.bytes_stream());
        let mut acc = StreamAccumulator::new(model);
        let stream = events
            .map(move |ev| -> Vec<ProviderResult<StreamEvent>> {
                match ev {
                    Err(e) => vec![Err(e)],
                    Ok(ev) => acc.feed(&ev.data),
                }
            })
            .flat_map(futures::stream::iter);
        Ok(stream.boxed())
    }
}

/// Assembles streamed deltas (text and fragmented tool calls) into a final response.
struct StreamAccumulator {
    model: String,
    text: String,
    calls: Vec<(String, String, String)>, // (id, name, args json fragments)
    stop: StopReason,
    usage: Usage,
    done: bool,
}

impl StreamAccumulator {
    fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            calls: Vec::new(),
            stop: StopReason::Other,
            usage: Usage::default(),
            done: false,
        }
    }

    fn feed(&mut self, data: &str) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return vec![Ok(self.finish())];
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => return vec![Err(ProviderError::Decode(format!("stream chunk: {e}")))],
        };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            self.done = true;
            return vec![Err(ProviderError::from_http(500, &err.to_string(), None))];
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

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> OpenAiCompatProvider {
        OpenAiCompatProvider::new(reqwest::Client::new(), "http://x/v1/", None)
    }

    #[test]
    fn encodes_tool_round_trip() {
        let req = ChatRequest {
            model: "m".into(),
            system: Some("sys".into()),
            messages: vec![
                Message::user("hi"),
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: "c1".into(),
                        name: "f".into(),
                        arguments: json!({"a": 1}),
                    }],
                },
                Message::tool_result("c1", "ok", false),
            ],
            tools: vec![ToolSpec {
                name: "f".into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: Some(100),
            ..Default::default()
        };
        let b = p().encode(&req, false);
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(
            b["messages"][2]["tool_calls"][0]["function"]["arguments"],
            "{\"a\":1}"
        );
        assert!(b["messages"][2]["content"].is_null());
        assert_eq!(b["messages"][3]["role"], "tool");
        assert_eq!(b["messages"][3]["tool_call_id"], "c1");
        assert_eq!(b["tools"][0]["function"]["name"], "f");
        assert_eq!(b["max_tokens"], 100);
        assert!(
            p().with_max_completion_tokens(true).encode(&req, false)["max_completion_tokens"]
                .is_number()
        );
    }

    #[test]
    fn decodes_tool_calls_and_usage() {
        let v = json!({
            "model": "gpt-x",
            "choices": [{"finish_reason": "tool_calls", "message": {"content": null,
              "tool_calls": [{"id": "c", "function": {"name": "f", "arguments": "{\"q\":\"x\"}"}}]}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        });
        let r = OpenAiCompatProvider::decode(&v, "m").unwrap();
        assert_eq!(r.stop_reason, StopReason::ToolUse);
        assert_eq!(r.tool_calls().next().unwrap().2["q"], "x");
        assert_eq!(r.usage.input_tokens, Some(10));
    }

    #[test]
    fn parses_openrouter_model_metadata() {
        let v = json!({"data": [{
            "id": "meta-llama/llama-3.3-70b-instruct", "name": "Llama 3.3 70B",
            "context_length": 131072,
            "pricing": {"prompt": "0.0000001", "completion": "0.0000003"},
            "architecture": {"input_modalities": ["text"]},
            "supported_parameters": ["tools", "temperature"]
        }]});
        let m = &OpenAiCompatProvider::parse_models(&v, false)[0];
        assert_eq!(m.context_window, Some(131072));
        assert!((m.pricing.as_ref().unwrap().input_per_mtok - 0.1).abs() < 1e-9);
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
    }

    #[test]
    fn plain_model_lists_leave_capabilities_unknown() {
        let v = json!({"data": [{"id": "gpt-x", "object": "model"}]});
        let m = &OpenAiCompatProvider::parse_models(&v, false)[0];
        assert_eq!(m.capabilities.tools, Support::Unknown);
        assert!(m.pricing.is_none(), "pricing must never be invented");
    }

    #[test]
    fn stream_accumulator_assembles_fragmented_tool_calls() {
        let mut a = StreamAccumulator::new("m".into());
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
}
