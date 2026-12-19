//! ConverseStream: event-stream messages -> neutral stream events.
//!
//! Event order (API_runtime_ConverseStream): `messageStart`, then per block
//! `contentBlockStart` (tool use only) / `contentBlockDelta` / `contentBlockStop`,
//! then `messageStop` (stop reason) and finally `metadata` (usage).
//! `Completed` is emitted on `metadata`, or at end of stream if `messageStop`
//! arrived but `metadata` did not.

use super::convert;
use super::errors;
use super::eventstream::{EventMessage, EventStreamDecoder};
use crate::error::ProviderError;
use crate::provider::{EventStream, ProviderResult};
use crate::types::*;
use bytes::Bytes;
use futures::{Stream, StreamExt};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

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
    blocks: BTreeMap<u64, Block>,
    stop: Option<String>,
    usage: Usage,
    done: bool,
}

impl Accumulator {
    pub(crate) fn new(model: String) -> Self {
        Self {
            model,
            blocks: BTreeMap::new(),
            stop: None,
            usage: Usage::default(),
            done: false,
        }
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    pub(crate) fn feed(&mut self, m: &EventMessage) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        match m.header_str(":message-type") {
            Some("event") => {}
            Some("exception") => {
                let t = m.header_str(":exception-type").unwrap_or_default();
                let v: Value = serde_json::from_slice(&m.payload).unwrap_or(Value::Null);
                let msg = v["message"]
                    .as_str()
                    .or_else(|| v["Message"].as_str())
                    .unwrap_or_default();
                return self.fail(errors::classify(t, 0, msg, None));
            }
            Some("error") => {
                let code = m.header_str(":error-code").unwrap_or_default();
                let msg = m.header_str(":error-message").unwrap_or_default();
                return self.fail(errors::classify(code, 0, msg, None));
            }
            other => {
                return self.fail(ProviderError::Decode(format!(
                    "event-stream: unexpected message type {other:?}"
                )));
            }
        }
        let v: Value = match serde_json::from_slice(&m.payload) {
            Ok(v) => v,
            Err(e) => return self.fail(ProviderError::Decode(format!("stream event: {e}"))),
        };
        let index = v["contentBlockIndex"].as_u64().unwrap_or(0);
        match m.header_str(":event-type").unwrap_or_default() {
            "contentBlockStart" => {
                let tu = &v["start"]["toolUse"];
                if tu.is_object() {
                    self.blocks.insert(
                        index,
                        Block::Tool {
                            id: tu["toolUseId"].as_str().unwrap_or_default().into(),
                            name: tu["name"].as_str().unwrap_or_default().into(),
                            json: String::new(),
                        },
                    );
                }
            }
            "contentBlockDelta" => {
                let d = &v["delta"];
                if let Some(t) = d["text"].as_str() {
                    let block = self
                        .blocks
                        .entry(index)
                        .or_insert_with(|| Block::Text(String::new()));
                    if let Block::Text(s) = block {
                        s.push_str(t);
                        return vec![Ok(StreamEvent::TextDelta {
                            text: t.to_string(),
                        })];
                    }
                } else if let Some(part) = d["toolUse"]["input"].as_str()
                    && let Some(Block::Tool { json, .. }) = self.blocks.get_mut(&index)
                {
                    json.push_str(part);
                }
                // reasoningContent and other deltas are not part of the neutral model.
            }
            "messageStop" => {
                self.stop = Some(v["stopReason"].as_str().unwrap_or_default().to_string());
            }
            "metadata" => {
                self.usage = convert::usage(&v["usage"]);
                if self.stop.is_some() {
                    return self.complete();
                }
            }
            _ => {} // messageStart, contentBlockStop
        }
        vec![]
    }

    /// Called when the byte stream ends.
    pub(crate) fn finish(&mut self) -> Vec<ProviderResult<StreamEvent>> {
        if self.done {
            return vec![];
        }
        if self.stop.is_some() {
            return self.complete();
        }
        self.fail(ProviderError::Network(
            "Bedrock stream ended before messageStop".into(),
        ))
    }

    fn fail(&mut self, e: ProviderError) -> Vec<ProviderResult<StreamEvent>> {
        self.done = true;
        vec![Err(e)]
    }

    fn complete(&mut self) -> Vec<ProviderResult<StreamEvent>> {
        self.done = true;
        let stop = match convert::stop_reason(self.stop.as_deref()) {
            Ok(s) => s,
            Err(e) => return vec![Err(e)],
        };
        let content = std::mem::take(&mut self.blocks)
            .into_values()
            .filter_map(|b| match b {
                Block::Text(t) if t.is_empty() => None,
                Block::Text(text) => Some(ContentPart::Text { text }),
                Block::Tool { id, name, json } => Some(ContentPart::ToolCall {
                    id,
                    name,
                    arguments: if json.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&json).unwrap_or(json!({"_raw": json}))
                    },
                }),
            })
            .collect();
        vec![Ok(StreamEvent::Completed {
            response: ChatResponse {
                model: self.model.clone(),
                message: Message {
                    role: Role::Assistant,
                    content,
                },
                stop_reason: stop,
                usage: self.usage,
            },
        })]
    }
}

struct State<S> {
    bytes: S,
    decoder: EventStreamDecoder,
    acc: Accumulator,
    pending: VecDeque<ProviderResult<StreamEvent>>,
    finished: bool,
    secret: String,
}

/// Turn a ConverseStream HTTP body into neutral stream events.
pub(crate) fn events<S>(bytes: S, model: String, secret: String) -> EventStream
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Send + Unpin + 'static,
{
    let state = State {
        bytes,
        decoder: EventStreamDecoder::default(),
        acc: Accumulator::new(model),
        pending: VecDeque::new(),
        finished: false,
        secret,
    };
    futures::stream::unfold(state, |mut st| async move {
        loop {
            if let Some(ev) = st.pending.pop_front() {
                return Some((ev, st));
            }
            if st.finished {
                return None;
            }
            match st.bytes.next().await {
                Some(Ok(chunk)) => match st.decoder.push(&chunk) {
                    Ok(msgs) => {
                        for m in &msgs {
                            st.pending.extend(st.acc.feed(m));
                        }
                    }
                    Err(e) => {
                        st.pending.push_back(Err(e));
                        st.finished = true;
                    }
                },
                Some(Err(e)) => {
                    let e = match ProviderError::from(e) {
                        ProviderError::Network(m) => {
                            ProviderError::Network(errors::redact(&m, &st.secret))
                        }
                        other => other,
                    };
                    st.pending.push_back(Err(e));
                    st.finished = true;
                }
                None => {
                    st.pending.extend(st.acc.finish());
                    st.finished = true;
                }
            }
            if st.acc.is_done() {
                st.finished = true;
            }
        }
    })
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::super::eventstream::{encode_event, encode_exception, parse_message};
    use super::*;
    use crate::error::FailureClass;

    fn ev(t: &str, v: Value) -> EventMessage {
        parse_message(&encode_event(t, &v)).unwrap()
    }

    fn feed_all(a: &mut Accumulator, evs: Vec<EventMessage>) -> Vec<ProviderResult<StreamEvent>> {
        evs.iter().flat_map(|e| a.feed(e)).collect()
    }

    #[test]
    fn accumulates_text_tool_input_stop_and_usage() {
        let mut a = Accumulator::new("m".into());
        let out = feed_all(
            &mut a,
            vec![
                ev("messageStart", json!({"role": "assistant"})),
                ev(
                    "contentBlockDelta",
                    json!({"contentBlockIndex": 0, "delta": {"text": "Hi"}}),
                ),
                ev(
                    "contentBlockDelta",
                    json!({"contentBlockIndex": 0, "delta": {"text": " there"}}),
                ),
                ev("contentBlockStop", json!({"contentBlockIndex": 0})),
                ev(
                    "contentBlockStart",
                    json!({"contentBlockIndex": 1, "start": {"toolUse": {"toolUseId": "tu", "name": "f"}}}),
                ),
                ev(
                    "contentBlockDelta",
                    json!({"contentBlockIndex": 1, "delta": {"toolUse": {"input": "{\"a\":"}}}),
                ),
                ev(
                    "contentBlockDelta",
                    json!({"contentBlockIndex": 1, "delta": {"toolUse": {"input": "2}"}}}),
                ),
                ev("contentBlockStop", json!({"contentBlockIndex": 1})),
                ev("messageStop", json!({"stopReason": "tool_use"})),
                ev(
                    "metadata",
                    json!({"usage": {"inputTokens": 12, "outputTokens": 7, "totalTokens": 19}, "metrics": {"latencyMs": 5}}),
                ),
            ],
        );
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], Ok(StreamEvent::TextDelta { text: "Hi".into() }));
        let Ok(StreamEvent::Completed { response }) = &out[2] else {
            panic!("{out:?}")
        };
        assert_eq!(response.text(), "Hi there");
        assert_eq!(response.tool_calls().next().unwrap().2["a"], 2);
        assert_eq!(response.stop_reason, StopReason::ToolUse);
        assert_eq!(
            response.usage,
            Usage {
                input_tokens: Some(12),
                output_tokens: Some(7),
                ..Default::default()
            }
        );
        assert!(a.is_done() && a.finish().is_empty());
    }

    #[test]
    fn completes_at_end_without_metadata_and_fails_without_stop() {
        let mut a = Accumulator::new("m".into());
        feed_all(
            &mut a,
            vec![
                ev(
                    "contentBlockDelta",
                    json!({"contentBlockIndex": 0, "delta": {"text": "x"}}),
                ),
                ev("messageStop", json!({"stopReason": "end_turn"})),
            ],
        );
        let out = a.finish();
        assert!(
            matches!(&out[0], Ok(StreamEvent::Completed { response }) if response.usage == Usage::default())
        );

        let mut a = Accumulator::new("m".into());
        a.feed(&ev("messageStart", json!({})));
        let err = a.finish().remove(0).unwrap_err();
        assert_eq!(err.class(), FailureClass::Transient);
    }

    #[test]
    fn exceptions_and_context_overflow_become_classified_errors() {
        let mut a = Accumulator::new("m".into());
        let out = a.feed(
            &parse_message(&encode_exception(
                "throttlingException",
                "Too many requests",
            ))
            .unwrap(),
        );
        assert_eq!(out[0].clone().unwrap_err().kind(), "rate_limited");
        assert!(
            a.feed(&ev("metadata", json!({}))).is_empty(),
            "nothing after an error"
        );

        let mut a = Accumulator::new("m".into());
        let out = a.feed(
            &parse_message(&encode_exception(
                "validationException",
                "Input is too long for requested model.",
            ))
            .unwrap(),
        );
        assert_eq!(out[0].clone().unwrap_err().kind(), "context_too_long");

        let mut a = Accumulator::new("m".into());
        let out = feed_all(
            &mut a,
            vec![
                ev(
                    "messageStop",
                    json!({"stopReason": "model_context_window_exceeded"}),
                ),
                ev("metadata", json!({"usage": {}})),
            ],
        );
        assert_eq!(out[0].clone().unwrap_err().kind(), "context_too_long");
    }

    #[tokio::test]
    async fn stream_adapter_handles_split_chunks_and_bad_frames() {
        let mut wire = encode_event(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 0, "delta": {"text": "ok"}}),
        );
        wire.extend(encode_event(
            "messageStop",
            &json!({"stopReason": "end_turn"}),
        ));
        wire.extend(encode_event(
            "metadata",
            &json!({"usage": {"inputTokens": 1, "outputTokens": 1}}),
        ));
        let chunks: Vec<Result<Bytes, reqwest::Error>> = wire
            .chunks(5)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        let out: Vec<_> = events(futures::stream::iter(chunks), "m".into(), String::new())
            .collect()
            .await;
        assert_eq!(out.len(), 2);
        assert!(matches!(out[1], Ok(StreamEvent::Completed { .. })));

        let mut bad = encode_event("messageStop", &json!({"stopReason": "end_turn"}));
        bad[13] ^= 0xff;
        let out: Vec<_> = events(
            futures::stream::iter(vec![Ok(Bytes::from(bad))]),
            "m".into(),
            String::new(),
        )
        .collect()
        .await;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].clone().unwrap_err().kind(), "decode");
    }
}
