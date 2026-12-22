use crate::error::ProviderError;
use crate::types::{ChatRequest, ChatResponse, ModelInfo, StreamEvent};
use async_trait::async_trait;
use futures::stream::BoxStream;

pub type ProviderResult<T> = Result<T, ProviderError>;
pub type EventStream = BoxStream<'static, ProviderResult<StreamEvent>>;

/// One connected account's model API. Implementations hold their own
/// credentials and HTTP client; nothing above the gateway touches either.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Models this account can use right now.
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>>;

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse>;

    /// Streaming chat. The stream ends with exactly one `Completed` event on success.
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream>;

    /// [`Self::chat`] in a context window of `context` tokens. Only servers
    /// that size a model's context per request use it (Ollama's `num_ctx`);
    /// the rest answer as `chat` does.
    async fn chat_within(&self, req: &ChatRequest, _context: u32) -> ProviderResult<ChatResponse> {
        self.chat(req).await
    }

    /// [`Self::chat_stream`] in a context window of `context` tokens, as [`Self::chat_within`].
    async fn chat_stream_within(
        &self,
        req: &ChatRequest,
        _context: u32,
    ) -> ProviderResult<EventStream> {
        self.chat_stream(req).await
    }

    /// GET `url` with this account's credentials, for a connection test.
    /// The gateway only passes URLs on the account's own server or the
    /// provider's default host.
    async fn authenticated_get(&self, _url: &str) -> ProviderResult<serde_json::Value> {
        Err(ProviderError::Unsupported(
            "this provider has no authenticated test request".into(),
        ))
    }
}
