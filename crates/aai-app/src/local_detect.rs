//! Detection of local model servers on this computer's fixed port list
//! (aai-gateway profiles/LOCAL_WIRING.md). Run only when the owner asks
//! (the Local AI screen's "Detect" button), never on a timer. Creates
//! nothing: adding an account stays a separate, confirmed step.

use crate::AppCore;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::ProviderKind;
use aai_gateway::profiles::local_detect::{
    self, Finding, LoopbackClient, PortState, ProbeHttp, Runtime,
};
use serde::Serialize;

/// One port's finding, with the provider kind to add it as.
#[derive(Debug, Clone, Serialize)]
pub struct LocalFinding {
    #[serde(flatten)]
    pub finding: Finding,
    /// Kind for a new account at `base_url`: the runtime's own kind, `custom`
    /// for an unidentified OpenAI-compatible server, `None` when nothing
    /// usable answered.
    pub provider: Option<ProviderKind>,
    /// Accounts already configured at this URL.
    pub existing_account_ids: Vec<AccountId>,
}

/// The catalogue kind of a detected runtime.
pub fn runtime_kind(r: Runtime) -> ProviderKind {
    match r {
        Runtime::Ollama => ProviderKind::Ollama,
        Runtime::LmStudio => ProviderKind::LmStudio,
        Runtime::LlamaCpp => ProviderKind::LlamaCpp,
        Runtime::Jan => ProviderKind::Jan,
        Runtime::Vllm => ProviderKind::Vllm,
        Runtime::LocalAi => ProviderKind::LocalAi,
        Runtime::Gpt4All => ProviderKind::Gpt4All,
        Runtime::Nim => ProviderKind::NvidiaNimSelfHosted,
    }
}

fn kind_for(state: &PortState) -> Option<ProviderKind> {
    match state {
        PortState::Found { runtime, .. } | PortState::Loading { runtime } => {
            Some(runtime_kind(*runtime))
        }
        PortState::NeedsKey { likely } => Some(likely.map_or(ProviderKind::Custom, runtime_kind)),
        PortState::OpenAiCompatible | PortState::Unknown => Some(ProviderKind::Custom),
        PortState::NotRunning | PortState::NotResponding | PortState::NotAModelServer => None,
    }
}

fn normalise(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

impl AppCore {
    /// Probe `127.0.0.1` on the fixed port list. Ports that answered with
    /// something other than a model server are left out.
    pub async fn detect_local(&self) -> CoreResult<Vec<LocalFinding>> {
        let client = LoopbackClient::new().map_err(CoreError::Internal)?;
        self.detect_local_with(&client).await
    }

    /// [`AppCore::detect_local`] over any HTTP client (tests use a fake one).
    pub async fn detect_local_with<C: ProbeHttp + ?Sized>(
        &self,
        client: &C,
    ) -> CoreResult<Vec<LocalFinding>> {
        let accounts = self.gateway.accounts().await?;
        Ok(local_detect::detect(client)
            .await
            .into_iter()
            .filter(|f| f.state != PortState::NotAModelServer)
            .map(|finding| {
                let url = normalise(&finding.base_url);
                let existing_account_ids = accounts
                    .iter()
                    .filter(|a| a.effective_base_url().is_some_and(|u| normalise(&u) == url))
                    .map(|a| a.id)
                    .collect();
                LocalFinding {
                    provider: kind_for(&finding.state),
                    finding,
                    existing_account_ids,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::profiles::local_detect::{FetchError, FetchResponse, Fetched};
    use async_trait::async_trait;

    /// Ollama on 11434; nothing anywhere else.
    struct FakeOllama;

    #[async_trait]
    impl ProbeHttp for FakeOllama {
        async fn get(&self, port: u16, path: &str) -> Fetched {
            let body = match (port, path) {
                (11434, "/api/version") => r#"{"version":"0.9.0"}"#,
                (11434, "/api/tags") => r#"{"models":[{"name":"llama3.2:3b"}]}"#,
                (11434, "/api/ps") => r#"{"models":[]}"#,
                _ => return Err(FetchError::Refused),
            };
            Ok(FetchResponse {
                status: 200,
                content_type: Some("application/json".into()),
                body: body.as_bytes().to_vec(),
            })
        }
    }

    #[tokio::test]
    async fn detection_maps_runtimes_to_kinds_and_marks_existing_accounts() {
        let core = AppCore::open_in_memory().await.unwrap();
        let found = core.detect_local_with(&FakeOllama).await.unwrap();
        let ollama = found
            .iter()
            .find(|f| f.finding.port == 11434)
            .expect("ollama port is in the plan");
        assert_eq!(ollama.provider, Some(ProviderKind::Ollama));
        assert_eq!(ollama.finding.models, ["llama3.2:3b"]);
        assert!(ollama.existing_account_ids.is_empty());
        assert!(
            found
                .iter()
                .filter(|f| f.finding.port != 11434)
                .all(|f| f.provider.is_none()),
            "closed ports suggest nothing"
        );

        let a = core
            .gateway
            .add_account(aai_gateway::NewAccount {
                provider: ProviderKind::Ollama,
                display_name: "Ollama".into(),
                base_url: Some(format!("{}/", ollama.finding.base_url)),
                api_key: None,
                account_group: None,
                priority: None,
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        let again = core.detect_local_with(&FakeOllama).await.unwrap();
        let ollama = again.iter().find(|f| f.finding.port == 11434).unwrap();
        assert_eq!(ollama.existing_account_ids, vec![a.id]);
    }

    #[test]
    fn unidentified_servers_are_offered_as_custom() {
        assert_eq!(kind_for(&PortState::Unknown), Some(ProviderKind::Custom));
        assert_eq!(
            kind_for(&PortState::NeedsKey { likely: None }),
            Some(ProviderKind::Custom)
        );
        assert_eq!(kind_for(&PortState::NotRunning), None);
    }
}
