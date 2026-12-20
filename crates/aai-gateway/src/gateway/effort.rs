//! Thinking levels: what a connected model accepts, and the last step before
//! a request leaves, where the level asked for becomes one the model has.

use super::*;
use crate::effort::{self, Effort, EffortSupport, EffortUse};
use std::borrow::Cow;

impl Gateway {
    /// The levels `model` accepts on this account, or `None` when that is
    /// not known. `tools`: the request offers tools.
    pub async fn effort_support(
        &self,
        id: AccountId,
        model: &str,
        tools: bool,
    ) -> Result<Option<EffortSupport>, GatewayError> {
        let a = self.account(id).await?;
        self.support_on(&a, model, tools).await
    }

    async fn support_on(
        &self,
        a: &ProviderAccount,
        model: &str,
        tools: bool,
    ) -> Result<Option<EffortSupport>, GatewayError> {
        let details = self
            .inner
            .models
            .list(Some(a.id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model)
            .map(|m| m.info.details)
            .unwrap_or_default();
        Ok(effort::support(a.provider, model, &details, tools))
    }

    /// Every request passes here, so a fallback model never receives a level
    /// it does not have. A request without a level is returned untouched;
    /// otherwise what was asked and what is sent is recorded.
    pub(super) async fn fit_effort<'r>(
        &self,
        a: &ProviderAccount,
        req: &'r ChatRequest,
        ctx: &CallContext,
    ) -> Result<Cow<'r, ChatRequest>, GatewayError> {
        let Some(asked) = req.effort else {
            return Ok(Cow::Borrowed(req));
        };
        let support = self.support_on(a, &req.model, req.needs_tools()).await?;
        let used = support.and_then(|s| effort::fit(asked, &s.levels));
        let outcome = EffortUse { asked, used };
        self.inner
            .usage
            .record_effort(a.id, &req.model, ctx, outcome)
            .await?;
        if !outcome.changed() {
            return Ok(Cow::Borrowed(req));
        }
        tracing::info!(
            model = %req.model, %asked, used = used.map(Effort::as_str),
            "this model has no such thinking level; using the nearest it has"
        );
        Ok(Cow::Owned(ChatRequest {
            effort: used,
            ..req.clone()
        }))
    }
}
