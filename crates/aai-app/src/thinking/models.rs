//! Puts an employee's saved thinking level on every model call of their runs.

use super::{ThinkingScope, ThinkingStore};
use aai_gateway::{CallContext, ChatRequest, ChatResponse};
use aai_runtime::{ModelClient, ModelFailure, ModelNeeds, ModelRef};
use async_trait::async_trait;

/// Wraps the runs' model client. Only adds the level: which model answers,
/// the budget gate and everything else is the inner client's.
pub(crate) struct ThinkingModels<M> {
    inner: M,
    store: ThinkingStore,
}

impl<M> ThinkingModels<M> {
    pub(crate) fn new(inner: M, store: ThinkingStore) -> Self {
        Self { inner, store }
    }
}

#[async_trait]
impl<M: ModelClient> ModelClient for ThinkingModels<M> {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        self.inner.select(needs, estimated_tokens, exclude).await
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let Some(employee) = ctx.employee_id.filter(|_| req.effort.is_none()) else {
            return self.inner.call(model, req, ctx).await;
        };
        match self.store.get(ThinkingScope::Employee(employee)).await {
            Ok(None) => self.inner.call(model, req, ctx).await,
            Ok(level) => {
                let req = ChatRequest {
                    effort: level,
                    ..req.clone()
                };
                self.inner.call(model, &req, ctx).await
            }
            Err(e) => {
                // Work goes on as if nothing had been chosen.
                tracing::warn!(%employee, error = %e, "the employee's thinking level could not be read");
                self.inner.call(model, req, ctx).await
            }
        }
    }
}
