//! The provider behind an account, for the local-model capability probe
//! (aai-models `probe`). A probe sends a handful of chat requests, so it is
//! only ever allowed against a server on this computer: a cloud model is
//! billed per token and is never probed.

use super::*;
use crate::error::is_loopback;

/// Why the probe will not run against an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ProbeRefusal {
    /// A cloud provider: every probe request would cost money.
    CloudModel { provider: ProviderKind },
    /// A local runtime (or a custom OpenAI-compatible server) configured on
    /// another machine. Only loopback endpoints are probed.
    NotLoopback { base_url: String },
    /// The account has no address to probe.
    NoBaseUrl,
}

impl ProbeRefusal {
    pub fn message(&self) -> String {
        match self {
            Self::CloudModel { provider } => format!(
                "the probe is not run for {}: it is a cloud provider and every probe request would cost money",
                provider.descriptor().name
            ),
            Self::NotLoopback { base_url } => format!(
                "the probe only runs against servers on this computer (127.0.0.1 or localhost); this account points at {base_url}"
            ),
            Self::NoBaseUrl => "the account has no server address to probe".into(),
        }
    }
}

/// May the probe run against `a`? Only a local runtime or a custom
/// OpenAI-compatible server, and only when its address is a loopback one.
pub fn probe_allowed(a: &ProviderAccount) -> Result<(), ProbeRefusal> {
    let d = a.provider.descriptor();
    if !d.local && a.provider != ProviderKind::Custom {
        return Err(ProbeRefusal::CloudModel {
            provider: a.provider,
        });
    }
    let raw = a.effective_base_url().ok_or(ProbeRefusal::NoBaseUrl)?;
    let loopback = reqwest::Url::parse(&raw)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .is_some_and(|u| is_loopback(&u));
    if loopback {
        Ok(())
    } else {
        Err(ProbeRefusal::NotLoopback { base_url: raw })
    }
}

impl Gateway {
    /// The account and its provider adapter, for a capability probe.
    /// `Ok(Err(refusal))` when the account may not be probed (cloud, or not
    /// on this computer). Requests sent through the returned adapter are not
    /// recorded as usage: they are local and cost nothing.
    pub async fn probe_provider(
        &self,
        id: AccountId,
    ) -> Result<Result<(ProviderAccount, Arc<dyn ModelProvider>), ProbeRefusal>, GatewayError> {
        let a = self.account(id).await?;
        if let Err(refusal) = probe_allowed(&a) {
            return Ok(Err(refusal));
        }
        let provider = self.provider(&a)?;
        Ok(Ok((a, provider)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn account(provider: ProviderKind, base_url: Option<&str>) -> ProviderAccount {
        ProviderAccount {
            id: AccountId::new(),
            provider,
            display_name: "a".into(),
            auth_method: AuthMethod::None,
            base_url: base_url.map(str::to_string),
            has_secret: false,
            account_group: None,
            priority: 0,
            enabled: true,
            monthly_limit_usd: None,
            default_model: None,
            health: AccountHealth::default(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn local_defaults_and_loopback_addresses_are_allowed() {
        assert_eq!(probe_allowed(&account(ProviderKind::Ollama, None)), Ok(()));
        assert_eq!(
            probe_allowed(&account(ProviderKind::LmStudio, None)),
            Ok(())
        );
        for url in [
            "http://127.0.0.1:9999/v1",
            "http://[::1]:8080/v1",
            "http://localhost:1234/v1",
        ] {
            assert_eq!(
                probe_allowed(&account(ProviderKind::Custom, Some(url))),
                Ok(()),
                "{url}"
            );
        }
    }

    #[test]
    fn cloud_and_remote_servers_are_refused() {
        assert!(matches!(
            probe_allowed(&account(
                ProviderKind::OpenAi,
                Some("http://127.0.0.1:1/v1")
            )),
            Err(ProbeRefusal::CloudModel { .. })
        ));
        assert!(matches!(
            probe_allowed(&account(
                ProviderKind::Ollama,
                Some("http://192.168.1.20:11434")
            )),
            Err(ProbeRefusal::NotLoopback { .. })
        ));
        assert!(matches!(
            probe_allowed(&account(
                ProviderKind::Custom,
                Some("https://api.example.com/v1")
            )),
            Err(ProbeRefusal::NotLoopback { .. })
        ));
        assert!(matches!(
            probe_allowed(&account(ProviderKind::Custom, Some("file:///127.0.0.1"))),
            Err(ProbeRefusal::NotLoopback { .. })
        ));
        assert!(matches!(
            probe_allowed(&account(ProviderKind::Custom, None)),
            Err(ProbeRefusal::NoBaseUrl)
        ));
        let msg = ProbeRefusal::CloudModel {
            provider: ProviderKind::OpenAi,
        }
        .message();
        assert!(msg.contains("cost money"), "{msg}");
    }
}
