//! Ollama's native `POST /api/chat` (<https://docs.ollama.com/api/chat>).
//!
//! Used instead of the OpenAI-compatible `/v1` because only the native API
//! takes `options.num_ctx`, the context the model is loaded with. Without it
//! Ollama uses its own default (4096 tokens, docs.ollama.com/faq) and cuts a
//! longer prompt without saying so; `/v1` has no field for it
//! (docs.ollama.com/api/openai-compatibility).
//!
//! Field names follow `api/types.go` (`ChatRequest`, `Message`, `ToolCall`,
//! `ChatResponse`, `Metrics`) in the Ollama source.

use crate::catalog::ProviderKind;
use crate::error::{ProviderError, classify_body_error};
use crate::provider::{EventStream, ProviderResult};
use crate::sse::{Feed, ended_early};
use crate::types::*;
use bytes::Bytes;
use futures::{Stream, StreamExt};
use serde_json::{Value, json};

const KIND: Option<ProviderKind> = Some(ProviderKind::Ollama);

/// The request body. `num_ctx`: the context to load the model with; `None`
/// leaves Ollama's own setting.
pub(super) fn encode(req: &ChatRequest, num_ctx: Option<u32>, stream: bool) -> Value {
    let mut messages = Vec::new();
    if let Some(sys) = &req.system {
        messages.push(json!({"role": "system", "content": sys}));
    }
    // A tool result names its tool too (`tool_name`), as `/v1` does from the call's id.
    let mut names = std::collections::HashMap::new();
    for m in &req.messages {
        match m.role {
            Role::Tool => {
                for p in &m.content {
                    if let ContentPart::ToolResult {
                        call_id, content, ..
                    } = p
                    {
                        let mut msg =
                            json!({"role": "tool", "content": content, "tool_call_id": call_id});
                        if let Some(name) = names.get(call_id.as_str()) {
                            msg["tool_name"] = json!(name);
                        }
                        messages.push(msg);
                    }
                }
            }
            Role::Assistant => {
                let calls: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::ToolCall {
                            id,
                            name,
                            arguments,
                        } => {
                            names.insert(id.as_str(), name.clone());
                            Some(json!({"id": id, "function": {"name": name, "arguments": arguments}}))
                        }
                        _ => None,
                    })
                    .collect();
                let mut msg = json!({"role": "assistant", "content": m.text()});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                messages.push(msg);
            }
            Role::User => {
                let images: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Image { data, .. } => Some(json!(data)),
                        _ => None,
                    })
                    .collect();
                let mut msg = json!({"role": "user", "content": m.text()});
                if !images.is_empty() {
                    msg["images"] = Value::Array(images);
                }
                messages.push(msg);
            }
        }
    }
    let mut options = serde_json::Map::new();
    if let Some(n) = num_ctx {
        options.insert("num_ctx".into(), json!(n));
    }
    if let Some(t) = req.max_tokens {
        options.insert("num_predict".into(), json!(t));
    }
    if let Some(t) = req.temperature {
        options.insert("temperature".into(), json!(t));
    }
    let mut body =
        json!({"model": req.model, "messages": messages, "stream": stream, "options": options});
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input_schema}}))
                .collect(),
        );
    }
    if let Some(schema) = &req.json_schema {
        body["format"] = schema.clone();
    }
    // The level names come from the model's own `/api/show` (see `crate::effort`).
    if let Some(e) = req.effort {
        body["think"] = json!(e);
    }
    body
}

/// An `error` in a body: a string, with an HTTP-like `status` beside it mid-stream.
fn body_error(v: &Value) -> Option<ProviderError> {
    let err = v.get("error").filter(|e| !e.is_null())?;
    Some(match err.as_str() {
        Some(message) => {
            classify_body_error(KIND, &json!({"message": message, "status": v["status"]}))
        }
        None => classify_body_error(KIND, err),
    })
}

fn calls_of(msg: &Value, seen: usize) -> Vec<ContentPart> {
    msg["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, c)| ContentPart::ToolCall {
            id: c["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("call_{}", seen + i), str::to_string),
            name: c["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            arguments: match &c["function"]["arguments"] {
                Value::Null => json!({}),
                // Some servers send the arguments as a JSON string.
                Value::String(s) => {
                    serde_json::from_str(s).unwrap_or_else(|_| json!({ "_raw": s }))
                }
                v => v.clone(),
            },
        })
        .collect()
}

fn stop_reason(done_reason: Option<&str>, has_calls: bool) -> StopReason {
    match done_reason {
        _ if has_calls => StopReason::ToolUse,
        Some("stop") => StopReason::EndTurn,
        Some("length") => StopReason::MaxTokens,
        _ => StopReason::Other,
    }
}

fn usage(v: &Value) -> Usage {
    let n = |v: &Value| v.as_u64().map(|n| n.min(u32::MAX as u64) as u32);
    Usage {
        input_tokens: n(&v["prompt_eval_count"]),
        output_tokens: n(&v["eval_count"]),
        cache_read_tokens: n(&v["prompt_eval_cached_count"]),
        cache_write_tokens: None,
    }
}

/// A whole (non-streamed) answer. Thinking (`message.thinking`) is not part
/// of the answer, as with `/v1`, where it comes as `reasoning`.
pub(super) fn decode(v: &Value, fallback_model: &str) -> ProviderResult<ChatResponse> {
    if let Some(e) = body_error(v) {
        return Err(e);
    }
    let msg = v
        .get("message")
        .filter(|m| m.is_object())
        .ok_or_else(|| ProviderError::Decode("Ollama answer has no message".into()))?;
    let mut content = Vec::new();
    if let Some(t) = msg["content"].as_str().filter(|t| !t.is_empty()) {
        content.push(ContentPart::Text { text: t.into() });
    }
    let calls = calls_of(msg, 0);
    let has_calls = !calls.is_empty();
    content.extend(calls);
    Ok(ChatResponse {
        model: v["model"].as_str().unwrap_or(fallback_model).to_string(),
        message: Message {
            role: Role::Assistant,
            content,
        },
        stop_reason: stop_reason(v["done_reason"].as_str(), has_calls),
        usage: usage(v),
    })
}

/// Assembles the streamed lines (one JSON object each) into a final response.
pub(super) struct Lines {
    model: String,
    text: String,
    calls: Vec<ContentPart>,
    done: bool,
}

impl Lines {
    pub(super) fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            calls: Vec::new(),
            done: false,
        }
    }
}

impl Feed for Lines {
    fn feed(&mut self, line: &str) -> Vec<ProviderResult<StreamEvent>> {
        if self.done || line.trim().is_empty() {
            return vec![];
        }
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                self.done = true;
                return vec![Err(ProviderError::Decode(format!("stream line: {e}")))];
            }
        };
        if let Some(e) = body_error(&v) {
            self.done = true;
            return vec![Err(e)];
        }
        let mut out = Vec::new();
        let msg = &v["message"];
        if let Some(t) = msg["content"].as_str().filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            out.push(Ok(StreamEvent::TextDelta { text: t.into() }));
        }
        let seen = self.calls.len();
        self.calls.extend(calls_of(msg, seen));
        if v["done"].as_bool() == Some(true) {
            self.done = true;
            let mut content = Vec::new();
            if !self.text.is_empty() {
                content.push(ContentPart::Text {
                    text: std::mem::take(&mut self.text),
                });
            }
            let has_calls = !self.calls.is_empty();
            content.append(&mut self.calls);
            out.push(Ok(StreamEvent::Completed {
                response: ChatResponse {
                    model: v["model"].as_str().unwrap_or(&self.model).to_string(),
                    message: Message {
                        role: Role::Assistant,
                        content,
                    },
                    stop_reason: stop_reason(v["done_reason"].as_str(), has_calls),
                    usage: usage(&v),
                },
            }));
        }
        out
    }

    fn finished(&self) -> bool {
        self.done
    }

    fn fail(&mut self) {
        self.done = true;
    }
}

/// Drive `acc` over a newline-delimited JSON byte stream. Like
/// [`crate::sse::drive`]: a stream that ends before `"done": true` is a failure.
pub(super) fn drive<F: Feed>(
    bytes: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
    acc: F,
) -> EventStream {
    let acc = std::sync::Arc::new(parking_lot::Mutex::new(acc));
    let buf = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<u8>::new()));
    let (tail, rest) = (acc.clone(), buf.clone());
    let body = bytes
        .map(move |chunk| match chunk {
            Err(e) => {
                acc.lock().fail();
                vec![Err(ProviderError::from(e))]
            }
            Ok(b) => {
                // Whole lines only, so a character split across chunks stays intact.
                let mut buf = buf.lock();
                buf.extend_from_slice(&b);
                let mut out = Vec::new();
                while let Some(pos) = buf.iter().position(|&c| c == b'\n') {
                    let line: Vec<u8> = buf.drain(..=pos).collect();
                    out.extend(acc.lock().feed(&String::from_utf8_lossy(&line)));
                }
                out
            }
        })
        .flat_map(futures::stream::iter);
    let end = futures::stream::once(async move {
        // The last line may come without a newline.
        let last = std::mem::take(&mut *rest.lock());
        let mut acc = tail.lock();
        let mut out = acc.feed(&String::from_utf8_lossy(&last));
        if !acc.finished() {
            out.push(Err(ended_early()));
        }
        out
    })
    .flat_map(futures::stream::iter);
    body.chain(end).boxed()
}

#[cfg(test)]
mod tests;
