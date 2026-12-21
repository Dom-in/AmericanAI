//! Converse wire format <-> neutral types, and model discovery parsing.
//! Shapes: https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html
//! and API_ListFoundationModels.html (see docs/integrations/providers/amazon-bedrock.md).

use crate::error::ProviderError;
use crate::provider::ProviderResult;
use crate::types::*;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

/// Build a Converse / ConverseStream request body (the model id goes in the path).
pub(crate) fn encode(req: &ChatRequest) -> ProviderResult<Value> {
    // Converse needs alternating user/assistant turns; tool results travel in
    // user turns. Merge adjacent same-role messages, as for Anthropic.
    let mut turns: Vec<(&str, Vec<Value>)> = Vec::new();
    let mut tool_names = BTreeSet::new();
    for m in &req.messages {
        let role = if m.role == Role::Assistant {
            "assistant"
        } else {
            "user"
        };
        let mut blocks = Vec::new();
        for p in &m.content {
            match p {
                // Bedrock rejects blank text blocks.
                ContentPart::Text { text } if text.trim().is_empty() => {}
                ContentPart::Text { text } => blocks.push(json!({"text": text})),
                ContentPart::Image { media_type, data } => blocks.push(json!({
                    "image": {"format": image_format(media_type)?, "source": {"bytes": data}}
                })),
                ContentPart::ToolCall {
                    id,
                    name,
                    arguments,
                } => {
                    tool_names.insert(name.as_str());
                    let input = if arguments.is_object() {
                        arguments.clone()
                    } else {
                        json!({})
                    };
                    blocks
                        .push(json!({"toolUse": {"toolUseId": id, "name": name, "input": input}}));
                }
                ContentPart::ToolResult {
                    call_id,
                    content,
                    is_error,
                } => {
                    let text = if content.trim().is_empty() {
                        "(no output)"
                    } else {
                        content
                    };
                    blocks.push(json!({"toolResult": {
                        "toolUseId": call_id,
                        "content": [{"text": text}],
                        "status": if *is_error { "error" } else { "success" },
                    }}));
                }
            }
        }
        if blocks.is_empty() {
            continue;
        }
        match turns.last_mut() {
            Some((r, b)) if *r == role => b.extend(blocks),
            _ => turns.push((role, blocks)),
        }
    }
    let messages: Vec<Value> = turns
        .into_iter()
        .map(|(role, content)| json!({"role": role, "content": content}))
        .collect();

    let mut body = json!({ "messages": messages });

    let mut system = req.system.clone().unwrap_or_default();
    if let Some(schema) = &req.json_schema {
        // Portable fallback, as in the Anthropic adapter: support for
        // `outputConfig.textFormat` per model is unconfirmed (see the doc).
        system.push_str(&format!(
            "\n\nRespond with only a JSON value matching this JSON Schema:\n{schema}"
        ));
    }
    if !system.trim().is_empty() {
        body["system"] = json!([{"text": system.trim()}]);
    }

    let mut inference = serde_json::Map::new();
    if let Some(n) = req.max_tokens {
        inference.insert("maxTokens".into(), json!(n));
    }
    if let Some(t) = req.temperature {
        inference.insert("temperature".into(), json!(t));
    }
    if !inference.is_empty() {
        body["inferenceConfig"] = Value::Object(inference);
    }
    if let Some(e) = req.effort {
        body["outputConfig"] = json!({ "effort": e });
    }

    let mut tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({"toolSpec": {
                "name": t.name,
                "description": t.description,
                "inputSchema": {"json": t.input_schema},
            }})
        })
        .collect();
    // Converse rejects toolUse/toolResult blocks unless toolConfig is present.
    // When history holds tool calls but the request offers no tools, declare
    // minimal specs for the names used so the history stays valid.
    if tools.is_empty() && !tool_names.is_empty() {
        tools = tool_names
            .into_iter()
            .map(|n| {
                json!({"toolSpec": {
                    "name": n,
                    "description": "Tool used earlier in this conversation.",
                    "inputSchema": {"json": {"type": "object"}},
                }})
            })
            .collect();
    }
    if !tools.is_empty() {
        body["toolConfig"] = json!({ "tools": tools });
    }
    super::cache::apply(req, &mut body);
    Ok(body)
}

fn image_format(media_type: &str) -> ProviderResult<&'static str> {
    match media_type.to_ascii_lowercase().as_str() {
        "image/png" => Ok("png"),
        "image/jpeg" | "image/jpg" => Ok("jpeg"),
        "image/gif" => Ok("gif"),
        "image/webp" => Ok("webp"),
        other => Err(ProviderError::InvalidRequest(format!(
            "Bedrock accepts png, jpeg, gif or webp images, not {other}"
        ))),
    }
}

/// Map a Converse `stopReason`. A context-window overflow is an error, so the
/// router can move the task to a model with a larger window.
pub(crate) fn stop_reason(s: Option<&str>) -> ProviderResult<StopReason> {
    Ok(match s {
        Some("end_turn") | Some("stop_sequence") => StopReason::EndTurn,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("tool_use") => StopReason::ToolUse,
        Some("guardrail_intervened") | Some("content_filtered") => StopReason::ContentFilter,
        Some("model_context_window_exceeded") => {
            return Err(ProviderError::ContextTooLong(
                "model_context_window_exceeded".into(),
            ));
        }
        _ => StopReason::Other,
    })
}

pub(crate) fn usage(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().map(|n| n.min(u32::MAX as u64) as u32);
    // Converse reports cache reads and writes beside `inputTokens`.
    Usage::from_split(
        n("inputTokens"),
        n("cacheReadInputTokens"),
        n("cacheWriteInputTokens"),
        n("outputTokens"),
    )
}

/// Decode a Converse response. Converse does not echo the model id, so the
/// requested one is used.
pub(crate) fn decode(v: &Value, model: &str) -> ProviderResult<ChatResponse> {
    let blocks = v["output"]["message"]["content"]
        .as_array()
        .ok_or_else(|| ProviderError::Decode("missing output.message.content".into()))?;
    let content = blocks
        .iter()
        .filter_map(|b| {
            if let Some(t) = b["text"].as_str() {
                return Some(ContentPart::Text {
                    text: t.to_string(),
                });
            }
            let tu = &b["toolUse"];
            if tu.is_object() {
                return Some(ContentPart::ToolCall {
                    id: tu["toolUseId"].as_str()?.to_string(),
                    name: tu["name"].as_str()?.to_string(),
                    arguments: if tu["input"].is_null() {
                        json!({})
                    } else {
                        tu["input"].clone()
                    },
                });
            }
            None // reasoningContent, citations, ... are not part of the neutral model
        })
        .collect();
    Ok(ChatResponse {
        model: model.to_string(),
        message: Message {
            role: Role::Assistant,
            content,
        },
        stop_reason: stop_reason(v["stopReason"].as_str())?,
        usage: usage(&v["usage"]),
    })
}

fn has(v: &Value, key: &str, item: &str) -> bool {
    v[key]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(item)))
}

fn foundation_info(m: &Value) -> Option<ModelInfo> {
    let mut info = ModelInfo::basic(m["modelId"].as_str()?);
    if let Some(n) = m["modelName"].as_str() {
        info.display_name = match m["providerName"].as_str() {
            Some(p) if !n.starts_with(p) => format!("{p} {n}"),
            _ => n.to_string(),
        };
    }
    // The listing carries no context window, max output, prices or tool flag.
    if let Some(b) = m["responseStreamingSupported"].as_bool() {
        info.capabilities.streaming = Support::from_bool(b);
    }
    if m["inputModalities"].is_array() {
        info.capabilities.vision = Support::from_bool(has(m, "inputModalities", "IMAGE"));
    }
    if m["outputModalities"].is_array() {
        info.capabilities.embeddings = Support::from_bool(has(m, "outputModalities", "EMBEDDING"));
    }
    info.details = m.clone();
    Some(info)
}

/// Parse ListFoundationModels and ListInferenceProfiles results.
///
/// A foundation model is listed only if it can be called on demand by its own
/// id. Models that need an inference profile (for example `us.anthropic...`)
/// appear through their active profiles instead, with the capabilities of the
/// underlying foundation model.
pub(crate) fn parse_models(foundation: &Value, profiles: &[Value]) -> Vec<ModelInfo> {
    let empty = vec![];
    let summaries = foundation["modelSummaries"].as_array().unwrap_or(&empty);
    let mut by_id: HashMap<&str, ModelInfo> = HashMap::new();
    let mut out = Vec::new();
    for m in summaries {
        let Some(info) = foundation_info(m) else {
            continue;
        };
        let on_demand = !m["inferenceTypesSupported"].is_array()
            || has(m, "inferenceTypesSupported", "ON_DEMAND");
        if on_demand {
            out.push(info.clone());
        }
        if let Some(id) = m["modelId"].as_str() {
            by_id.insert(id, info);
        }
    }
    for page in profiles {
        for p in page["inferenceProfileSummaries"]
            .as_array()
            .unwrap_or(&empty)
        {
            let Some(id) = p["inferenceProfileId"].as_str() else {
                continue;
            };
            if p["status"].as_str().is_some_and(|s| s != "ACTIVE") {
                continue;
            }
            // Take capabilities from the first underlying foundation model.
            let base = p["models"].as_array().and_then(|ms| {
                ms.iter().find_map(|x| {
                    let arn = x["modelArn"].as_str()?;
                    by_id.get(arn.rsplit('/').next()?)
                })
            });
            let mut info = ModelInfo::basic(id);
            if let Some(b) = base {
                info.capabilities = b.capabilities;
            }
            if let Some(n) = p["inferenceProfileName"].as_str() {
                info.display_name = n.to_string();
            }
            info.details = p.clone();
            out.push(info);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_messages_tools_images_and_config() {
        let req = ChatRequest {
            model: "anthropic.claude".into(),
            system: Some("Be brief.".into()),
            messages: vec![
                Message {
                    role: Role::User,
                    content: vec![
                        ContentPart::Text {
                            text: "look".into(),
                        },
                        ContentPart::Image {
                            media_type: "image/jpeg".into(),
                            data: "QUJD".into(),
                        },
                    ],
                },
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: "t1".into(),
                        name: "lookup".into(),
                        arguments: json!({"q": "x"}),
                    }],
                },
                Message::tool_result("t1", "found", false),
                Message::user("and?"),
            ],
            tools: vec![ToolSpec {
                name: "lookup".into(),
                description: "Look up".into(),
                input_schema: json!({"type": "object"}),
            }],
            max_tokens: Some(100),
            temperature: Some(0.5),
            json_schema: None,
            cache_breakpoints: vec![],
            effort: Some(crate::Effort::High),
        };
        let b = encode(&req).unwrap();
        assert_eq!(b["system"], json!([{"text": "Be brief."}]));
        assert_eq!(
            b["inferenceConfig"],
            json!({"maxTokens": 100, "temperature": 0.5})
        );
        assert_eq!(b["outputConfig"], json!({"effort": "high"}));
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "tool result merges with the next user text");
        assert_eq!(msgs[0]["content"][1]["image"]["format"], "jpeg");
        assert_eq!(msgs[0]["content"][1]["image"]["source"]["bytes"], "QUJD");
        assert_eq!(msgs[1]["content"][0]["toolUse"]["toolUseId"], "t1");
        assert_eq!(msgs[2]["content"][0]["toolResult"]["status"], "success");
        assert_eq!(
            msgs[2]["content"][0]["toolResult"]["content"][0]["text"],
            "found"
        );
        assert_eq!(msgs[2]["content"][1]["text"], "and?");
        assert_eq!(
            b["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"],
            json!({"type": "object"})
        );
        assert!(b.get("model").is_none(), "model id travels in the path");
    }

    #[test]
    fn history_tool_calls_without_tools_get_minimal_specs() {
        let req = ChatRequest {
            messages: vec![
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: "t".into(),
                        name: "f".into(),
                        arguments: Value::Null,
                    }],
                },
                Message::tool_result("t", "", true),
            ],
            ..Default::default()
        };
        let b = encode(&req).unwrap();
        assert_eq!(b["toolConfig"]["tools"][0]["toolSpec"]["name"], "f");
        assert_eq!(
            b["messages"][0]["content"][0]["toolUse"]["input"],
            json!({})
        );
        assert_eq!(
            b["messages"][1]["content"][0]["toolResult"]["status"],
            "error"
        );
        assert!(b.get("inferenceConfig").is_none());
        assert!(b.get("outputConfig").is_none());
    }

    #[test]
    fn rejects_unsupported_image_types() {
        let req = ChatRequest {
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentPart::Image {
                    media_type: "image/tiff".into(),
                    data: String::new(),
                }],
            }],
            ..Default::default()
        };
        assert_eq!(encode(&req).unwrap_err().kind(), "invalid_request");
    }

    #[test]
    fn decodes_text_tool_use_usage_and_stop_reasons() {
        let v = json!({
            "output": {"message": {"role": "assistant", "content": [
                {"text": "Checking."},
                {"reasoningContent": {"reasoningText": {"text": "hmm"}}},
                {"toolUse": {"toolUseId": "tu", "name": "lookup", "input": {"q": "rust"}}}
            ]}},
            "stopReason": "tool_use",
            "usage": {"inputTokens": 20, "outputTokens": 9, "totalTokens": 29}
        });
        let r = decode(&v, "m").unwrap();
        assert_eq!(r.model, "m");
        assert_eq!(r.text(), "Checking.");
        assert_eq!(r.tool_calls().next().unwrap().2["q"], "rust");
        assert_eq!(r.stop_reason, StopReason::ToolUse);
        assert_eq!(r.usage.input_tokens, Some(20));
        assert_eq!(r.usage.output_tokens, Some(9));

        assert_eq!(
            stop_reason(Some("guardrail_intervened")).unwrap(),
            StopReason::ContentFilter
        );
        assert_eq!(
            stop_reason(Some("max_tokens")).unwrap(),
            StopReason::MaxTokens
        );
        assert_eq!(
            stop_reason(Some("malformed_tool_use")).unwrap(),
            StopReason::Other
        );
        assert_eq!(
            stop_reason(Some("model_context_window_exceeded"))
                .unwrap_err()
                .kind(),
            "context_too_long"
        );
        assert!(decode(&json!({}), "m").is_err());
    }

    #[test]
    fn discovery_keeps_on_demand_models_and_active_profiles() {
        let fm = json!({"modelSummaries": [
            {"modelId": "amazon.nova-lite-v1:0", "modelName": "Nova Lite", "providerName": "Amazon",
             "inputModalities": ["TEXT", "IMAGE"], "outputModalities": ["TEXT"],
             "responseStreamingSupported": true, "inferenceTypesSupported": ["ON_DEMAND"]},
            {"modelId": "anthropic.claude-x-v1:0", "modelName": "Claude X", "providerName": "Anthropic",
             "inputModalities": ["TEXT", "IMAGE"], "outputModalities": ["TEXT"],
             "responseStreamingSupported": true, "inferenceTypesSupported": ["INFERENCE_PROFILE"]},
            {"modelId": "amazon.titan-embed-text-v2:0", "modelName": "Titan Embed", "providerName": "Amazon",
             "inputModalities": ["TEXT"], "outputModalities": ["EMBEDDING"],
             "inferenceTypesSupported": ["ON_DEMAND"]}
        ]});
        let profiles = [json!({"inferenceProfileSummaries": [
            {"inferenceProfileId": "us.anthropic.claude-x-v1:0", "inferenceProfileName": "US Claude X",
             "status": "ACTIVE", "type": "SYSTEM_DEFINED",
             "models": [{"modelArn": "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-x-v1:0"}]},
            {"inferenceProfileId": "old", "status": "INACTIVE", "models": []}
        ]})];
        let ms = parse_models(&fm, &profiles);
        let ids: Vec<&str> = ms.iter().map(|m| m.model_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "amazon.nova-lite-v1:0",
                "amazon.titan-embed-text-v2:0",
                "us.anthropic.claude-x-v1:0"
            ]
        );
        assert_eq!(ms[0].display_name, "Amazon Nova Lite");
        assert_eq!(ms[0].capabilities.vision, Support::Yes);
        assert_eq!(ms[0].capabilities.tools, Support::Unknown);
        assert_eq!(ms[0].context_window, None);
        assert!(ms[0].pricing.is_none());
        assert_eq!(ms[1].capabilities.embeddings, Support::Yes);
        assert_eq!(ms[2].display_name, "US Claude X");
        assert_eq!(
            ms[2].capabilities.vision,
            Support::Yes,
            "inherited from the base model"
        );
        assert_eq!(ms[2].capabilities.streaming, Support::Yes);
    }
}
