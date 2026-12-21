//! Anthropic Messages API adapter.

mod cache;
mod sampling;
mod stream;

pub(crate) use sampling::version as claude_version;

use crate::cache::BreakpointAt;
use crate::catalog::ProviderKind;
use crate::effort;
use crate::error::ProviderError;
use crate::http;
use crate::profiles;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use stream::Accumulator;

const KIND: Option<ProviderKind> = Some(ProviderKind::Anthropic);

const API_VERSION: &str = "2023-06-01";
/// Anthropic requires max_tokens; used when the caller sets none.
const DEFAULT_MAX_TOKENS: u32 = effort::ANTHROPIC_DEFAULT_MAX_TOKENS;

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
        // For each neutral message: (wire turn, block) of its last block.
        let mut last_block: Vec<Option<(usize, usize)>> = Vec::new();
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
            let n = blocks.len();
            match out.last_mut() {
                Some((r, b)) if r == role => b.extend(blocks),
                _ => out.push((role.to_string(), blocks)),
            }
            let turn = out.len() - 1;
            let len = out[turn].1.len();
            last_block.push((n > 0).then(|| (turn, len - 1)));
        }
        let marks = cache::limit(&req.cache_breakpoints);
        for at in &marks {
            if let BreakpointAt::Message { index } = at
                && let Some(Some((t, b))) = last_block.get(*index)
            {
                out[*t].1[*b]["cache_control"] = cache::ephemeral();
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
            "max_tokens": effort::sent_output_limit(ProviderKind::Anthropic, req).unwrap_or(DEFAULT_MAX_TOKENS),
            "messages": messages,
        });
        if let Some(e) = req.effort {
            body["output_config"] = json!({ "effort": e });
        }
        if !system.trim().is_empty() {
            body["system"] = if marks.contains(&BreakpointAt::System) {
                json!([{"type": "text", "text": system.trim(), "cache_control": cache::ephemeral()}])
            } else {
                json!(system.trim())
            };
        }
        // GW-22: Claude 4.7+ and Mythos reject sampling parameters.
        if let Some(t) = req.temperature
            && sampling::accepts_sampling(&req.model)
        {
            body["temperature"] = json!(t);
        }
        if !req.tools.is_empty() {
            let mut tools: Vec<Value> = req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.input_schema})).collect();
            // Tools render before system, so a mark on the last tool closes
            // the static prefix even when the system prompt changes.
            if marks.contains(&BreakpointAt::Tools)
                && let Some(last) = tools.last_mut()
            {
                last["cache_control"] = cache::ephemeral();
            }
            body["tools"] = Value::Array(tools);
        }
        if stream {
            body["stream"] = json!(true);
        }
        profiles::adjust_request(KIND, &req.model, &mut body);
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
            usage: usage(&v["usage"]),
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

/// Anthropic reports `input_tokens` as the uncached remainder only; the
/// cache reads and writes come in their own fields. Absent fields stay `None`.
pub(crate) fn usage(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().map(|n| n.min(u32::MAX as u64) as u32);
    Usage::from_split(
        n("input_tokens"),
        n("cache_read_input_tokens"),
        n("cache_creation_input_tokens"),
        n("output_tokens"),
    )
}

pub(crate) fn stop_reason(s: Option<&str>) -> StopReason {
    match s {
        Some("end_turn") | Some("stop_sequence") => StopReason::EndTurn,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("tool_use") => StopReason::ToolUse,
        Some("refusal") => StopReason::ContentFilter,
        _ => StopReason::Other,
    }
}

impl AnthropicProvider {
    /// POST a Messages request. A 400 that names a sampling parameter the
    /// body carries is retried once without sampling parameters (GW-22
    /// safety net for model ids the version rule cannot read).
    async fn post(&self, mut body: Value) -> ProviderResult<reqwest::Response> {
        let send = |b: &Value| {
            http::send(
                KIND,
                self.req(
                    self.client
                        .post(format!("{}/v1/messages", self.base_url))
                        .json(b),
                ),
            )
        };
        match send(&body).await {
            Err(e) if sampling::names_rejected_sampling(&e, &body) => {
                tracing::info!(
                    model = body["model"].as_str().unwrap_or_default(),
                    "model rejected sampling parameters; retrying without them"
                );
                sampling::strip(&mut body);
                send(&body).await
            }
            other => other,
        }
    }
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let v = http::json(
            KIND,
            self.req(
                self.client
                    .get(format!("{}/v1/models?limit=1000", self.base_url)),
            ),
        )
        .await?;
        if let Some(parsed) = profiles::parse_models(KIND, &v) {
            return parsed;
        }
        Ok(Self::parse_models(&v))
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let resp = self.post(Self::encode(req, false)).await?;
        let v: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::Decode(e.to_string()))?;
        Self::decode(&v)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let resp = self.post(Self::encode(req, true)).await?;
        Ok(crate::sse::drive(
            resp.bytes_stream(),
            Accumulator::new(req.model.clone()),
        ))
    }

    async fn authenticated_get(&self, url: &str) -> ProviderResult<Value> {
        http::json(KIND, self.req(self.client.get(url))).await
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
    fn a_thinking_level_is_sent_only_when_chosen() {
        let ask = |effort, max_tokens| {
            let req = ChatRequest {
                model: "claude-opus-5-5".into(),
                messages: vec![Message::user("q")],
                effort,
                max_tokens,
                ..Default::default()
            };
            AnthropicProvider::encode(&req, false)
        };
        let unset = ask(None, None);
        assert!(unset.get("output_config").is_none());
        assert_eq!(unset["max_tokens"], DEFAULT_MAX_TOKENS);
        let high = ask(Some(crate::Effort::High), None);
        assert_eq!(high["output_config"], json!({"effort": "high"}));
        assert_eq!(high["max_tokens"], 32_000);
        // The caller's own limit is kept.
        assert_eq!(ask(Some(crate::Effort::Max), Some(500))["max_tokens"], 500);
    }

    /// GW-22: no temperature for models that reject it.
    #[test]
    fn omits_temperature_for_models_that_reject_it() {
        let ask = |model: &str| ChatRequest {
            model: model.into(),
            messages: vec![Message::user("q")],
            temperature: Some(0.3),
            ..Default::default()
        };
        let old = AnthropicProvider::encode(&ask("claude-sonnet-4-5-20250929"), false);
        assert!((old["temperature"].as_f64().unwrap() - 0.3).abs() < 1e-6);
        let new = AnthropicProvider::encode(&ask("claude-opus-4-7"), false);
        assert!(new.get("temperature").is_none());
    }
}
