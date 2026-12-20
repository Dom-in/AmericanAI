//! Responses API adapter for "ChatGPT plan" accounts.
//!
//! Requests follow OpenAI's preview limits
//! (<https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations>):
//! always `store: false` and `stream: true`, the whole history in `input`,
//! function tools grouped in a namespace, and none of the fields OpenAI lists
//! as unsupported (`max_output_tokens`, `temperature`, ... are dropped).

mod stream;

use crate::catalog::ProviderKind;
use crate::chatgpt::TokenSource;
use crate::http;
use crate::profiles;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use aai_core::id::AccountId;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use stream::Accumulator;

const KIND: Option<ProviderKind> = Some(ProviderKind::ChatGptPlan);

/// The namespace our tools are sent in.
const NAMESPACE: &str = "americanai";

pub struct ChatGptPlanProvider {
    client: reqwest::Client,
    tokens: TokenSource,
    account: AccountId,
}

impl ChatGptPlanProvider {
    pub(crate) fn new(client: reqwest::Client, tokens: TokenSource, account: AccountId) -> Self {
        Self {
            client,
            tokens,
            account,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.tokens.endpoints().api)
    }
}

fn encode(req: &ChatRequest) -> Value {
    let mut input = Vec::new();
    for m in &req.messages {
        encode_message(m, &mut input);
    }
    let mut body = json!({
        "model": req.model,
        "input": input,
        "store": false,
        "stream": true,
    });
    if let Some(system) = &req.system {
        body["instructions"] = json!(system);
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function", "name": t.name, "description": t.description,
                    "parameters": t.input_schema, "strict": false,
                })
            })
            .collect();
        body["tools"] = json!([{
            "type": "namespace",
            "name": NAMESPACE,
            "description": "Tools of the AmericanAI app.",
            "tools": tools,
        }]);
    }
    if let Some(schema) = &req.json_schema {
        body["text"] = json!({"format": {
            "type": "json_schema", "name": "output", "schema": schema, "strict": false,
        }});
    }
    body
}

fn flush(role: &str, content: &mut Vec<Value>, input: &mut Vec<Value>) {
    if !content.is_empty() {
        let content = std::mem::take(content);
        input.push(json!({"type": "message", "role": role, "content": content}));
    }
}

/// One message becomes one or more input items, in their original order.
fn encode_message(m: &Message, input: &mut Vec<Value>) {
    let (role, text_type) = match m.role {
        Role::Assistant => ("assistant", "output_text"),
        Role::User | Role::Tool => ("user", "input_text"),
    };
    let mut content: Vec<Value> = Vec::new();
    for p in &m.content {
        match p {
            ContentPart::Text { text } if text.is_empty() => {}
            ContentPart::Text { text } => content.push(json!({"type": text_type, "text": text})),
            ContentPart::Image { media_type, data } => content.push(json!({
                "type": "input_image",
                "image_url": format!("data:{media_type};base64,{data}"),
            })),
            ContentPart::ToolCall {
                id,
                name,
                arguments,
            } => {
                flush(role, &mut content, input);
                input.push(json!({
                    "type": "function_call", "call_id": id, "namespace": NAMESPACE,
                    "name": name, "arguments": arguments.to_string(),
                }));
            }
            ContentPart::ToolResult {
                call_id,
                content: output,
                ..
            } => {
                flush(role, &mut content, input);
                input.push(json!({
                    "type": "function_call_output", "call_id": call_id, "output": output,
                }));
            }
        }
    }
    flush(role, &mut content, input);
}

#[async_trait]
impl ModelProvider for ChatGptPlanProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let v = self.authenticated_get(&self.url("models")).await?;
        profiles::chatgpt_plan::parse_models(&v).unwrap_or_else(|| Ok(Vec::new()))
    }

    /// OpenAI only streams on this route, so a plain answer is the collected stream.
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let mut events = self.chat_stream(req).await?;
        while let Some(event) = events.next().await {
            if let StreamEvent::Completed { response } = event? {
                return Ok(response);
            }
        }
        Err(crate::sse::ended_early())
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let token = self.tokens.access_token(self.account).await?;
        let resp = http::send(
            KIND,
            self.client
                .post(self.url("responses"))
                .bearer_auth(token)
                .json(&encode(req)),
        )
        .await?;
        Ok(crate::sse::drive(
            resp.bytes_stream(),
            Accumulator::new(req.model.clone()),
        ))
    }

    async fn authenticated_get(&self, url: &str) -> ProviderResult<Value> {
        let token = self.tokens.access_token(self.account).await?;
        http::json(KIND, self.client.get(url).bearer_auth(token)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_only_what_the_route_accepts() {
        let body = encode(&ChatRequest {
            model: "m".into(),
            system: Some("be brief".into()),
            messages: vec![Message::user("hi")],
            max_tokens: Some(5),
            temperature: Some(0.3),
            ..Default::default()
        });
        assert_eq!(
            body,
            json!({
                "model": "m", "store": false, "stream": true, "instructions": "be brief",
                "input": [{"type": "message", "role": "user",
                           "content": [{"type": "input_text", "text": "hi"}]}],
            })
        );
    }

    #[test]
    fn tools_travel_in_a_namespace_and_history_keeps_its_order() {
        let call = Message {
            role: Role::Assistant,
            content: vec![
                ContentPart::Text {
                    text: "Looking".into(),
                },
                ContentPart::ToolCall {
                    id: "c1".into(),
                    name: "read".into(),
                    arguments: json!({"p": 1}),
                },
            ],
        };
        let body = encode(&ChatRequest {
            model: "m".into(),
            messages: vec![call, Message::tool_result("c1", "data", false)],
            tools: vec![ToolSpec {
                name: "read".into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            }],
            ..Default::default()
        });
        assert_eq!(body["tools"][0]["type"], "namespace");
        assert_eq!(body["tools"][0]["tools"][0]["name"], "read");
        let kinds: Vec<_> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["message", "function_call", "function_call_output"]);
        assert_eq!(body["input"][0]["content"][0]["type"], "output_text");
        assert_eq!(body["input"][1]["arguments"], r#"{"p":1}"#);
        assert_eq!(body["input"][1]["namespace"], NAMESPACE);
    }
}
