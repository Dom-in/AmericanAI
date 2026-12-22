//! The context window a request is sent in, for servers that size a model's
//! context per request (Ollama's `num_ctx`). The same window the router and
//! the runtime's context budget use, so what they trim to is what the model
//! gets, and nothing is cut by the server without a word.

use super::*;
use crate::providers::ollama::DEFAULT_CONTEXT;

impl Gateway {
    /// `None`: the account's server sizes its context itself.
    pub(super) async fn context_for(
        &self,
        a: &ProviderAccount,
        model: &str,
    ) -> Result<Option<u32>, GatewayError> {
        if a.provider != ProviderKind::Ollama {
            return Ok(None);
        }
        let entry = self
            .inner
            .models
            .list(Some(a.id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model);
        Ok(Some(entry.as_ref().map_or(DEFAULT_CONTEXT, window)))
    }
}

impl Gateway {
    /// Ollama models carry the window they are sent in, so everyone planning
    /// with `info.context_window` (router, context budget, model list) uses
    /// the number Ollama gets. Models found by an earlier version still hold
    /// their trained maximum there until they are listed again.
    pub(super) async fn sized(
        &self,
        mut models: Vec<RegisteredModel>,
    ) -> Result<Vec<RegisteredModel>, GatewayError> {
        let ollama: std::collections::HashSet<AccountId> = self
            .inner
            .accounts
            .list()
            .await?
            .into_iter()
            .filter(|a| a.provider == ProviderKind::Ollama)
            .map(|a| a.id)
            .collect();
        for m in models.iter_mut().filter(|m| ollama.contains(&m.account_id)) {
            m.info.context_window = Some(window(m));
        }
        Ok(models)
    }
}

/// The owner's own window for the model when they set one; otherwise the
/// discovered one, at most [`DEFAULT_CONTEXT`] (models found by an earlier
/// version carry their trained maximum). Never above the trained maximum.
fn window(m: &RegisteredModel) -> u32 {
    let chosen = match m.overrides.context_window {
        Some(own) => own,
        None => m
            .info
            .context_window
            .map_or(DEFAULT_CONTEXT, |w| w.min(DEFAULT_CONTEXT)),
    };
    let trained = m.info.details["context_length"]
        .as_u64()
        .map(|t| t.min(u64::from(u32::MAX)) as u32);
    trained.map_or(chosen, |t| chosen.min(t)).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(discovered: Option<u32>, own: Option<u32>, trained: Option<u32>) -> RegisteredModel {
        let mut info = ModelInfo::basic("qwen3.5:4b");
        info.context_window = own.or(discovered);
        if let Some(t) = trained {
            info.details = json!({"context_length": t});
        }
        RegisteredModel {
            account_id: AccountId::new(),
            info,
            overrides: ModelOverrides {
                context_window: own,
                ..Default::default()
            },
            available: true,
            discovered_at: aai_core::now(),
            last_verified_at: None,
        }
    }

    #[test]
    fn the_owners_window_wins_up_to_the_trained_maximum() {
        assert_eq!(window(&entry(Some(16_384), None, Some(262_144))), 16_384);
        // Found by an earlier version, with the trained maximum as its window.
        assert_eq!(window(&entry(Some(262_144), None, None)), DEFAULT_CONTEXT);
        assert_eq!(window(&entry(None, None, None)), DEFAULT_CONTEXT);
        assert_eq!(window(&entry(Some(2_048), None, Some(2_048))), 2_048);
        assert_eq!(
            window(&entry(Some(16_384), Some(65_536), Some(262_144))),
            65_536
        );
        assert_eq!(
            window(&entry(Some(16_384), Some(65_536), Some(32_768))),
            32_768
        );
    }
}
