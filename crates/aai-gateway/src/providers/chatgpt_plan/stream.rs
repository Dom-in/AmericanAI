//! Turns Responses API stream events into neutral events. Only
//! `response.completed` is a success; a limit can still arrive mid-stream.

use crate::error::{ProviderError, classify_body_error, truncate};
use crate::profiles::chatgpt_plan::by_code;
use crate::sse::Feed;
use crate::types::*;
use serde_json::{Value, json};

pub(super) struct Accumulator {
    model: String,
    /// Finished output items, for when the last event does not repeat them.
    items: Vec<Value>,
    finished: bool,
}

impl Accumulator {
    pub fn new(model: String) -> Self {
        Self {
            model,
            items: Vec::new(),
            finished: false,
        }
    }

    fn complete(&mut self, response: &Value, cut_off: Option<StopReason>) -> StreamEvent {
        let items = match response["output"].as_array() {
            Some(list) if !list.is_empty() => list.clone(),
            _ => std::mem::take(&mut self.items),
        };
        let mut content = Vec::new();
        let (mut calls, mut refused) = (false, false);
        for item in &items {
            match item["type"].as_str() {
                Some("message") => {
                    for part in item["content"].as_array().into_iter().flatten() {
                        let refusal = part["refusal"].as_str();
                        refused |= refusal.is_some();
                        let text = part["text"].as_str().or(refusal);
                        if let Some(t) = text.filter(|t| !t.is_empty()) {
                            content.push(ContentPart::Text { text: t.into() });
                        }
                    }
                }
                Some("function_call") => {
                    calls = true;
                    let args = item["arguments"].as_str().unwrap_or("{}");
                    content.push(ContentPart::ToolCall {
                        id: item["call_id"].as_str().unwrap_or_default().into(),
                        name: item["name"].as_str().unwrap_or_default().into(),
                        arguments: serde_json::from_str(args)
                            .unwrap_or_else(|_| json!({ "_raw": args })),
                    });
                }
                _ => {}
            }
        }
        let stop_reason = cut_off.unwrap_or(if calls {
            StopReason::ToolUse
        } else if refused {
            StopReason::ContentFilter
        } else {
            StopReason::EndTurn
        });
        let u = &response["usage"];
        let n = |v: &Value| v.as_u64().map(|n| n.min(u64::from(u32::MAX)) as u32);
        StreamEvent::Completed {
            response: ChatResponse {
                model: response["model"].as_str().unwrap_or(&self.model).into(),
                message: Message {
                    role: Role::Assistant,
                    content,
                },
                stop_reason,
                usage: Usage {
                    input_tokens: n(&u["input_tokens"]),
                    output_tokens: n(&u["output_tokens"]),
                    cache_read_tokens: n(&u["input_tokens_details"]["cached_tokens"]),
                    cache_write_tokens: None,
                },
            },
        }
    }

    fn last(
        &mut self,
        result: Result<StreamEvent, ProviderError>,
    ) -> Vec<Result<StreamEvent, ProviderError>> {
        self.finished = true;
        vec![result]
    }
}

fn failure(err: &Value) -> ProviderError {
    let code = err["code"].as_str().unwrap_or_default();
    by_code(code, err["param"].as_str()).unwrap_or_else(|| match code {
        "context_length_exceeded" => {
            ProviderError::ContextTooLong(truncate(&err["message"].to_string(), 300))
        }
        "rate_limit_exceeded" => ProviderError::RateLimited { retry_after: None },
        _ => classify_body_error(None, err),
    })
}

impl Feed for Accumulator {
    fn feed(&mut self, data: &str) -> Vec<Result<StreamEvent, ProviderError>> {
        if self.finished || data == "[DONE]" {
            return vec![];
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => return self.last(Err(ProviderError::Decode(format!("stream event: {e}")))),
        };
        match v["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => match v["delta"].as_str() {
                Some(t) if !t.is_empty() => vec![Ok(StreamEvent::TextDelta { text: t.into() })],
                _ => vec![],
            },
            "response.output_item.done" => {
                self.items.push(v["item"].clone());
                vec![]
            }
            "response.completed" => {
                let done = self.complete(&v["response"], None);
                self.last(Ok(done))
            }
            "response.incomplete" => {
                let why = v["response"]["incomplete_details"]["reason"]
                    .as_str()
                    .unwrap_or("no reason given");
                let result = match why {
                    "max_output_tokens" => {
                        Ok(self.complete(&v["response"], Some(StopReason::MaxTokens)))
                    }
                    "content_filter" => {
                        Ok(self.complete(&v["response"], Some(StopReason::ContentFilter)))
                    }
                    other => Err(ProviderError::Server {
                        status: 500,
                        message: format!(
                            "the answer was left incomplete: {}",
                            truncate(other, 100)
                        ),
                    }),
                };
                self.last(result)
            }
            "response.failed" => self.last(Err(failure(&v["response"]["error"]))),
            "error" => {
                let err = if v["error"].is_object() {
                    &v["error"]
                } else {
                    &v
                };
                self.last(Err(failure(err)))
            }
            _ => vec![],
        }
    }

    fn finished(&self) -> bool {
        self.finished
    }

    fn fail(&mut self) {
        self.finished = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[Value]) -> Vec<Result<StreamEvent, ProviderError>> {
        let mut a = Accumulator::new("m".into());
        events.iter().flat_map(|e| a.feed(&e.to_string())).collect()
    }

    #[test]
    fn collects_text_tools_and_usage() {
        let out = run(&[
            json!({"type": "response.output_text.delta", "delta": "Hi"}),
            json!({"type": "response.output_item.done", "item": {"type": "message",
                "content": [{"type": "output_text", "text": "Hi"}]}}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call",
                "call_id": "c", "name": "read", "namespace": "americanai", "arguments": "{\"a\":1}"}}),
            json!({"type": "response.completed", "response": {"model": "m-1", "output": [],
                "usage": {"input_tokens": 9, "output_tokens": 3,
                          "input_tokens_details": {"cached_tokens": 4}}}}),
        ]);
        assert_eq!(out.len(), 2);
        let Ok(StreamEvent::Completed { response }) = &out[1] else {
            panic!("{out:?}")
        };
        assert_eq!(response.text(), "Hi");
        assert_eq!(response.stop_reason, StopReason::ToolUse);
        assert_eq!(response.tool_calls().next().unwrap().1, "read");
        assert_eq!(response.usage.input_tokens, Some(9));
        assert_eq!(response.usage.cache_read_tokens, Some(4));
    }

    #[test]
    fn a_limit_can_arrive_after_text() {
        let out = run(&[
            json!({"type": "response.output_text.delta", "delta": "Hi"}),
            json!({"type": "response.failed", "response": {"error":
                {"code": "subscription_sharing_usage_limit_exceeded", "message": "x"}}}),
            json!({"type": "response.completed", "response": {}}),
        ]);
        assert_eq!(out.len(), 2, "nothing counts after the failure");
        assert!(matches!(out[1], Err(ProviderError::QuotaExhausted(_))));
    }

    #[test]
    fn an_incomplete_answer_is_not_a_normal_one() {
        let cut = run(&[json!({"type": "response.incomplete", "response": {
            "incomplete_details": {"reason": "max_output_tokens"}}})]);
        assert!(matches!(&cut[0], Ok(StreamEvent::Completed { response })
            if response.stop_reason == StopReason::MaxTokens));
        let odd = run(&[json!({"type": "response.incomplete", "response": {}})]);
        assert!(odd[0].is_err());
    }
}
