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
}
