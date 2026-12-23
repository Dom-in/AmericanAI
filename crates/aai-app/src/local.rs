//! Detection of local model servers (Ollama, LM Studio, llama.cpp, LocalAI, vLLM).
//!
//! A probe is a real HTTP request to the server's model-listing endpoint. It
//! creates nothing: the caller decides whether to add an account afterwards.

use crate::AppCore;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::{Protocol, ProviderKind};
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct LocalProbe {
    pub provider: ProviderKind,
    pub provider_name: String,
    /// The URL that was probed.
    pub base_url: String,
    /// A server answered with a model listing this provider's protocol understands.
    pub reachable: bool,
    /// Model ids the server reported. Empty when unreachable or when it has none loaded.
    pub models: Vec<String>,
    pub latency_ms: u64,
    /// Why the probe failed, when it did.
    pub error: Option<String>,
    /// Accounts already configured for this provider at this URL.
    pub existing_account_ids: Vec<AccountId>,
    /// Other local providers whose default URL is the same. An answer on a
    /// shared port cannot tell which of them is running.
    pub shares_default_url_with: Vec<ProviderKind>,
}

/// Local providers that listen on a network port (everything local except the in-process mock).
pub fn local_server_kinds() -> Vec<ProviderKind> {
    ProviderKind::ALL
        .into_iter()
        .filter(|k| k.is_local_server())
        .collect()
}

fn probe_client() -> Result<reqwest::Client, CoreError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(1500))
        .timeout(Duration::from_millis(4000))
        .no_proxy()
        .build()
        .map_err(|e| CoreError::Internal(format!("http client: {e}")))
}

fn normalise(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

async fn list_models(
    client: &reqwest::Client,
    protocol: Protocol,
    base: &str,
) -> Result<Vec<String>, String> {
    let base = base.trim_end_matches('/');
    let (url, list_key, id_key) = match protocol {
        Protocol::Ollama => (format!("{base}/api/tags"), "models", "name"),
        _ => (format!("{base}/models"), "data", "id"),
    };
    let resp = client.get(&url).send().await.map_err(|e| {
        if e.is_timeout() {
            "no answer before the timeout".to_string()
        } else if e.is_connect() {
            "nothing is listening at this address".to_string()
        } else {
            e.to_string()
        }
    })?;
    if !resp.status().is_success() {
        return Err(format!(
            "the server answered HTTP {} for {url}",
            resp.status().as_u16()
        ));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| "the server answered, but not with a model listing".to_string())?;
    let list = body
        .get(list_key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| "the server answered, but not with a model listing".to_string())?;
    Ok(list
        .iter()
        .filter_map(|m| m.get(id_key).and_then(|v| v.as_str()).map(str::to_string))
        .collect())
}

impl AppCore {
    /// Probe one local provider at `base_url`, or at its default address.
    pub async fn probe_local(
        &self,
        provider: ProviderKind,
        base_url: Option<String>,
    ) -> CoreResult<LocalProbe> {
        let d = provider.descriptor();
        if !provider.is_local_server() {
            return Err(CoreError::Invalid(format!(
                "{} is not a local model server",
                d.name
            )));
        }
        let base_url = base_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .or_else(|| d.default_base_url.map(str::to_string))
            .ok_or_else(|| CoreError::Invalid("a base URL is required".into()))?;
        match reqwest::Url::parse(&base_url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => {}
            _ => {
                return Err(CoreError::Invalid(format!(
                    "\"{base_url}\" is not a valid http(s) URL"
                )));
            }
        }

        let started = Instant::now();
        let result = list_models(&probe_client()?, d.protocol, &base_url).await;
        let latency_ms = started.elapsed().as_millis() as u64;

        let existing_account_ids = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .filter(|a| {
                a.provider == provider
                    && a.effective_base_url()
                        .is_some_and(|u| normalise(&u) == normalise(&base_url))
            })
            .map(|a| a.id)
            .collect();
        let shares_default_url_with = local_server_kinds()
            .into_iter()
            .filter(|k| {
                *k != provider
                    && k.descriptor()
                        .default_base_url
                        .is_some_and(|u| normalise(u) == normalise(&base_url))
            })
            .collect();
        let (reachable, models, error) = match result {
            Ok(models) => (true, models, None),
            Err(e) => (false, vec![], Some(e)),
        };
        Ok(LocalProbe {
            provider,
            provider_name: d.name.to_string(),
            base_url,
            reachable,
            models,
            latency_ms,
            error,
            existing_account_ids,
            shares_default_url_with,
        })
    }

    /// Probe every local provider at its default address, concurrently.
    pub async fn probe_all_local(&self) -> CoreResult<Vec<LocalProbe>> {
        futures::future::join_all(
            local_server_kinds()
                .into_iter()
                .map(|k| self.probe_local(k, None)),
        )
        .await
        .into_iter()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Minimal HTTP server answering every request with `body`.
    async fn serve(status: &'static str, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = sock.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn detects_an_ollama_server_and_lists_its_models() {
        let core = AppCore::open_in_memory().await.unwrap();
        let url = serve(
            "200 OK",
            r#"{"models":[{"name":"llama3.2:3b","size":2019393189},{"name":"qwen2.5-coder:7b"}]}"#,
        )
        .await;
        let p = core
            .probe_local(ProviderKind::Ollama, Some(url.clone()))
            .await
            .unwrap();
        assert!(p.reachable, "{:?}", p.error);
        assert_eq!(p.models, vec!["llama3.2:3b", "qwen2.5-coder:7b"]);
        assert!(p.existing_account_ids.is_empty());

        let account = core
            .gateway
            .add_account(aai_gateway::NewAccount {
                provider: ProviderKind::Ollama,
                display_name: "Ollama".into(),
                base_url: Some(format!("{url}/")),
                api_key: None,
                account_group: None,
                priority: None,
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        let again = core
            .probe_local(ProviderKind::Ollama, Some(url))
            .await
            .unwrap();
        assert_eq!(again.existing_account_ids, vec![account.id]);
    }

    #[tokio::test]
    async fn openai_compatible_servers_are_probed_at_models() {
        let core = AppCore::open_in_memory().await.unwrap();
        let url = serve("200 OK", r#"{"object":"list","data":[{"id":"phi-4"}]}"#).await;
        let p = core
            .probe_local(ProviderKind::LmStudio, Some(url))
            .await
            .unwrap();
        assert!(p.reachable);
        assert_eq!(p.models, vec!["phi-4"]);
    }

    #[tokio::test]
    async fn an_unrelated_server_or_a_closed_port_is_not_reported_as_reachable() {
        let core = AppCore::open_in_memory().await.unwrap();
        let other = serve("404 Not Found", "{}").await;
        let p = core
            .probe_local(ProviderKind::Vllm, Some(other))
            .await
            .unwrap();
        assert!(!p.reachable);
        assert!(p.error.unwrap().contains("404"));

        // Bind then drop to get a port that is certainly closed.
        let closed = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let p = core
            .probe_local(ProviderKind::Ollama, Some(closed))
            .await
            .unwrap();
        assert!(!p.reachable);
        assert!(p.models.is_empty());
        assert!(p.error.is_some());
    }

    #[tokio::test]
    async fn only_local_servers_can_be_probed_and_shared_ports_are_declared() {
        let core = AppCore::open_in_memory().await.unwrap();
        assert!(matches!(
            core.probe_local(ProviderKind::OpenAi, None).await,
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.probe_local(ProviderKind::Mock, None).await,
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.probe_local(ProviderKind::Ollama, Some("not a url".into()))
                .await,
            Err(CoreError::Invalid(_))
        ));
        // Ollama, LM Studio, llama.cpp, LocalAI, vLLM, NIM (self-hosted), Jan, GPT4All,
        // and since 0.1.5 llamafile, KoboldCpp, text-generation-webui, Docker Model
        // Runner, Lemonade Server and Foundry Local.
        assert_eq!(local_server_kinds().len(), 14);
        let llama = ProviderKind::LlamaCpp
            .descriptor()
            .default_base_url
            .unwrap();
        let localai = ProviderKind::LocalAi.descriptor().default_base_url.unwrap();
        assert_eq!(
            normalise(llama),
            normalise(localai),
            "this test documents why shares_default_url_with exists"
        );
    }
}
