//! Building the provider adapter behind an account.

use super::*;
use crate::catalog::{Discovery, Endpoint};
use crate::providers::{BedrockCredentials, BedrockProvider, ChatGptPlanProvider};

impl Gateway {
    // ---- providers ------------------------------------------------------

    /// Replace the provider behind an account with a scripted mock (tests).
    pub fn install_provider(&self, id: AccountId, provider: Arc<dyn ModelProvider>) {
        self.inner.providers.write().insert(id, provider);
    }

    pub(super) fn provider(
        &self,
        a: &ProviderAccount,
    ) -> Result<Arc<dyn ModelProvider>, GatewayError> {
        if let Some(p) = self.inner.providers.read().get(&a.id) {
            return Ok(p.clone());
        }
        if a.provider == ProviderKind::ChatGptPlan {
            let p: Arc<dyn ModelProvider> = Arc::new(ChatGptPlanProvider::new(
                self.inner.direct_client.clone(),
                self.plans().source,
                a.id,
            ));
            self.inner.providers.write().insert(a.id, p.clone());
            return Ok(p);
        }
        if a.provider == ProviderKind::PairedDevice {
            // Not kept: it only names the account.
            return Ok(Arc::new(super::devices::PairedDeviceProvider {
                devices: self.paired_devices()?,
                account: a.id,
            }));
        }
        let d = a.provider.descriptor();
        let key = if a.has_secret {
            self.inner.secrets.get(&a.secret_ref())?
        } else {
            None
        };
        if d.requires_api_key && key.is_none() {
            return Err(ProviderError::MissingCredential(format!(
                "no stored API key for \"{}\"",
                a.display_name
            ))
            .into());
        }
        let url = a.effective_base_url();
        let client = self.inner.client.clone();
        let need_url = || {
            url.clone()
                .ok_or_else(|| GatewayError::Invalid("account has no base URL".into()))
        };
        if !d.adapter_ready {
            return Err(ProviderError::Unsupported(format!(
                "{} cannot be connected yet: {}",
                d.name, d.notes
            ))
            .into());
        }
        let p: Arc<dyn ModelProvider> = match d.protocol {
            Protocol::AnthropicMessages => Arc::new(AnthropicProvider::new(
                client,
                &need_url()?,
                key.unwrap_or_default(),
            )),
            Protocol::Ollama => Arc::new(OllamaProvider::new(client, &need_url()?)),
            Protocol::OpenAiChat => {
                let models_url = match d.discovery {
                    Discovery::List { endpoint } => resolve_endpoint(a, endpoint).ok(),
                    _ => None,
                };
                Arc::new(
                    OpenAiCompatProvider::new(client, &need_url()?, key)
                        .with_max_completion_tokens(a.provider == ProviderKind::OpenAi)
                        .local(d.local)
                        .kind(a.provider)
                        .models_url(models_url)
                        .features(d.chat),
                )
            }
            Protocol::Bedrock => {
                let url = need_url()?;
                let region = bedrock_region(&url).ok_or_else(|| {
                    GatewayError::Invalid(format!(
                        "\"{url}\" is not a Bedrock runtime address (https://bedrock-runtime.{{region}}.amazonaws.com)"
                    ))
                })?;
                Arc::new(BedrockProvider::new(
                    client,
                    &region,
                    BedrockCredentials::ApiKey(key.unwrap_or_default()),
                )?)
            }
            Protocol::Watsonx | Protocol::ChatGptPlan | Protocol::PairedDevice => {
                return Err(
                    ProviderError::Unsupported(format!("{} has no adapter yet", d.name)).into(),
                );
            }
            Protocol::Mock => Arc::new(MockProvider::new(&["mock-fast", "mock-smart"])),
        };
        self.inner.providers.write().insert(a.id, p.clone());
        Ok(p)
    }
}

/// Turn a catalogue endpoint into a URL for this account. A relative path is
/// resolved on the account's own base URL. A fixed URL is only used while the
/// account is on the provider's default address, so a saved key never goes to
/// a host it was not entered for.
pub(super) fn resolve_endpoint(a: &ProviderAccount, ep: Endpoint) -> Result<String, GatewayError> {
    match ep {
        Endpoint::Relative(path) => {
            let base = a
                .effective_base_url()
                .ok_or_else(|| GatewayError::Invalid("account has no base URL".into()))?;
            let base = format!("{}/", base.trim_end_matches('/'));
            reqwest::Url::parse(&base)
                .and_then(|u| u.join(path))
                .map(|u| u.to_string())
                .map_err(|e| GatewayError::Invalid(format!("bad base URL: {e}")))
        }
        Endpoint::Absolute(url) => {
            let default = a.provider.descriptor().default_base_url;
            let on_default = match a.base_url.as_deref() {
                None => true,
                Some(u) => {
                    default.is_some_and(|d| d.trim_end_matches('/') == u.trim_end_matches('/'))
                }
            };
            if on_default {
                Ok(url.to_string())
            } else {
                Err(GatewayError::Invalid(
                    "this check only runs against the provider's default address".into(),
                ))
            }
        }
    }
}

/// `bedrock-runtime.{region}.amazonaws.com` -> region.
fn bedrock_region(url: &str) -> Option<String> {
    let host = reqwest::Url::parse(url).ok()?.host_str()?.to_string();
    let rest = host.strip_prefix("bedrock-runtime.")?;
    let region = rest.strip_suffix(".amazonaws.com")?;
    (!region.is_empty() && !region.contains('.')).then(|| region.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bedrock_regions() {
        assert_eq!(
            bedrock_region("https://bedrock-runtime.eu-west-1.amazonaws.com").as_deref(),
            Some("eu-west-1")
        );
        assert_eq!(bedrock_region("https://example.com"), None);
    }
}
