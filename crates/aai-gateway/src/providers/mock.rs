//! Deterministic mock provider.
//!
//! Lets the entire system (routing, fallback, agents, companies) be exercised
//! without network access or spending money. Responses are either scripted per
//! call, or one fixed trial line that repeats nothing of the request. Every request is recorded for assertions.

use crate::error::ProviderError;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use async_trait::async_trait;
use futures::StreamExt;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

/// What the mock says when no reply was scripted. It repeats nothing of the
/// request and does not pretend to answer.
pub const TRIAL_REPLY: &str = "Practice mode: this is not a real AI. Nothing read your message, \
     so this is not an answer. Connect an AI to get real answers.";

#[derive(Debug, Clone)]
pub enum MockStep {
    Respond(ChatResponse),
    Text(String),
    Fail(ProviderError),
}

#[derive(Clone)]
pub struct MockProvider {
    inner: Arc<Mutex<MockState>>,
}

struct MockState {
    models: Vec<ModelInfo>,
    script: VecDeque<MockStep>,
    requests: Vec<ChatRequest>,
    list_error: Option<ProviderError>,
}

impl MockProvider {
    /// A mock offering the given model ids, each with tools and vision support and zero pricing.
    pub fn new(models: &[&str]) -> Self {
        let models = models
            .iter()
            .map(|id| {
                let mut m = ModelInfo::basic(*id);
                m.context_window = Some(32_000);
                m.capabilities = Capabilities {
                    streaming: Support::Yes,
                    tools: Support::Yes,
                    vision: Support::Yes,
                    structured_output: Support::Yes,
                    ..Default::default()
                };
                m.pricing = Some(Pricing {
                    input_per_mtok: 0.0,
                    output_per_mtok: 0.0,
                    source: InfoSource::Local,
                });
                m
            })
            .collect();
        Self {
            inner: Arc::new(Mutex::new(MockState {
                models,
                script: VecDeque::new(),
                requests: vec![],
                list_error: None,
            })),
        }
    }

    pub fn with_models(models: Vec<ModelInfo>) -> Self {
        let p = Self::new(&[]);
        p.inner.lock().models = models;
        p
    }

    /// Queue the outcome of the next call(s).
    pub fn push(&self, step: MockStep) -> &Self {
        self.inner.lock().script.push_back(step);
        self
    }

    pub fn fail_listing(&self, e: ProviderError) {
        self.inner.lock().list_error = Some(e);
    }

    pub fn requests(&self) -> Vec<ChatRequest> {
        self.inner.lock().requests.clone()
    }

    fn next(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let mut st = self.inner.lock();
        st.requests.push(req.clone());
        if !req.model.is_empty() && !st.models.iter().any(|m| m.model_id == req.model) {
            return Err(ProviderError::ModelNotFound(req.model.clone()));
        }
        let usage = Usage {
            input_tokens: Some(req.estimate_tokens()),
            output_tokens: Some(8),
            ..Default::default()
        };
        match st.script.pop_front() {
            Some(MockStep::Respond(r)) => Ok(r),
            Some(MockStep::Fail(e)) => Err(e),
            Some(MockStep::Text(t)) => Ok(text_response(&req.model, t, usage)),
            // Never an echo: the request holds the app's own instructions,
            // and a trial reply that repeats them reads as an answer.
            None => Ok(text_response(
                &req.model,
                format!("[mock:{}] {TRIAL_REPLY}", req.model),
                usage,
            )),
        }
    }
}

fn text_response(model: &str, text: String, usage: Usage) -> ChatResponse {
    ChatResponse {
        model: model.to_string(),
        message: Message::assistant(text),
        stop_reason: StopReason::EndTurn,
        usage,
    }
}

#[async_trait]
impl ModelProvider for MockProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let st = self.inner.lock();
        match &st.list_error {
            Some(e) => Err(e.clone()),
            None => Ok(st.models.clone()),
        }
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.next(req)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let resp = self.next(req)?;
        // Split the text into word-sized deltas so streaming consumers are exercised.
        let mut events: Vec<ProviderResult<StreamEvent>> = resp
            .text()
            .split_inclusive(' ')
            .map(|w| {
                Ok(StreamEvent::TextDelta {
                    text: w.to_string(),
                })
            })
            .collect();
        events.push(Ok(StreamEvent::Completed { response: resp }));
        Ok(futures::stream::iter(events).boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn echoes_deterministically_and_follows_script() {
        let p = MockProvider::new(&["m1"]);
        let req = ChatRequest {
            model: "m1".into(),
            messages: vec![Message::user("ping")],
            ..Default::default()
        };
        let said = p.chat(&req).await.unwrap().text();
        assert_eq!(said, format!("[mock:m1] {TRIAL_REPLY}"));
        assert!(!said.contains("ping"), "the request is never echoed");
        p.push(MockStep::Fail(ProviderError::RateLimited {
            retry_after: None,
        }));
        assert!(matches!(
            p.chat(&req).await,
            Err(ProviderError::RateLimited { .. })
        ));
        assert_eq!(p.requests().len(), 2);
    }

    #[tokio::test]
    async fn stream_ends_with_completed() {
        let p = MockProvider::new(&["m1"]);
        let req = ChatRequest {
            model: "m1".into(),
            messages: vec![Message::user("a b c")],
            ..Default::default()
        };
        let evs: Vec<_> = p.chat_stream(&req).await.unwrap().collect().await;
        assert!(matches!(
            evs.last().unwrap(),
            Ok(StreamEvent::Completed { .. })
        ));
        assert!(evs.len() > 2);
    }

    #[tokio::test]
    async fn unknown_model_is_reported() {
        let p = MockProvider::new(&["m1"]);
        let req = ChatRequest {
            model: "nope".into(),
            messages: vec![Message::user("x")],
            ..Default::default()
        };
        assert!(matches!(
            p.chat(&req).await,
            Err(ProviderError::ModelNotFound(_))
        ));
    }
}
