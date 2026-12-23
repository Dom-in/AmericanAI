//! Catalogue of supported provider kinds.
//!
//! This is static knowledge about *how to talk to* a provider (protocol,
//! default endpoint, regions, auth, how its key is tested), never about which
//! models exist: models are always discovered live from the account or
//! entered by the owner. Facts come from `docs/integrations/providers/*.md`.

mod cloud;
mod hosts;
mod local;
mod more_hosts;
mod more_local;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// OpenAI Chat Completions (also served by most other vendors and local servers).
    OpenAiChat,
    /// Anthropic Messages API.
    AnthropicMessages,
    /// OpenAI-compatible chat plus Ollama's native model-management API.
    Ollama,
    /// Amazon Bedrock Converse API (`providers/bedrock`).
    Bedrock,
    /// IBM watsonx.ai: needs an IAM token exchange and a project id. No adapter yet.
    Watsonx,
    /// OpenAI Responses API with a ChatGPT plan sign-in (`providers/chatgpt_plan`).
    ChatGptPlan,
    /// Over the Bridge to another computer of the owner's (`gateway::PairedDevices`).
    PairedDevice,
    /// Deterministic in-process provider for tests and offline demos.
    Mock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Anthropic,
    OpenAi,
    Gemini,
    Xai,
    DeepSeek,
    Mistral,
    OpenRouter,
    Together,
    Fireworks,
    Groq,
    Perplexity,
    Cohere,
    HuggingFace,
    Ollama,
    LmStudio,
    LlamaCpp,
    LocalAi,
    Vllm,
    /// Any OpenAI-compatible endpoint the user supplies.
    Custom,
    Mock,
    AzureFoundry,
    Ai21,
    Bedrock,
    Watsonx,
    NvidiaNim,
    NvidiaNimSelfHosted,
    Cerebras,
    #[serde(rename = "deepinfra")]
    DeepInfra,
    Novita,
    #[serde(rename = "sambanova")]
    SambaNova,
    Hyperbolic,
    #[serde(rename = "siliconflow")]
    SiliconFlow,
    BaiduQianfan,
    AlibabaModelStudio,
    TencentHunyuan,
    Zai,
    Moonshot,
    #[serde(rename = "minimax")]
    MiniMax,
    AimlApi,
    VercelAiGateway,
    #[serde(rename = "litellm")]
    LiteLlm,
    CloudflareWorkersAi,
    Baseten,
    Jan,
    #[serde(rename = "gpt4all")]
    Gpt4All,
    // Added in 0.1.5 (catalog/more_hosts.rs, catalog/more_local.rs).
    MetaModelApi,
    Nebius,
    Scaleway,
    #[serde(rename = "ovhcloud")]
    OvhCloud,
    Ionos,
    Upstage,
    Reka,
    Featherless,
    Chutes,
    Friendli,
    Nscale,
    Venice,
    Requesty,
    #[serde(rename = "stepfun")]
    StepFun,
    Pollinations,
    Parasail,
    InferenceNet,
    NanoGpt,
    GmiCloud,
    VolcengineArk,
    Llamafile,
    #[serde(rename = "koboldcpp")]
    KoboldCpp,
    #[serde(rename = "text_generation_webui")]
    TextGenWebUi,
    DockerModelRunner,
    Lemonade,
    FoundryLocal,
    /// The user's ChatGPT plan through "Sign in with ChatGPT" (`crate::chatgpt`).
    /// Not an OpenAI API key: the two are never exchanged for one another.
    ChatGptPlan,
    /// Another computer of the owner's, paired over the Bridge. Added by
    /// pairing it, never by hand.
    PairedDevice,
}

/// One region or site of a provider. Keys usually do not cross regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Region {
    pub id: &'static str,
    pub label: &'static str,
    pub base_url: &'static str,
}

/// An HTTP path used for discovery or a key test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "path", rename_all = "snake_case")]
pub enum Endpoint {
    /// Resolved against the account's base URL (`../x` climbs one segment).
    Relative(&'static str),
    /// A fixed URL on the provider's own host. Only used while the account
    /// uses the provider's default address, so a saved key never goes to a
    /// host it was not entered for.
    Absolute(&'static str),
}

/// How "Test connection" proves the key works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum KeyTest {
    /// The model list requires the key, so listing models proves it.
    ModelsList,
    /// A named authenticated GET (balance, key info, ...). Generates no
    /// tokens; whether the provider bills it is not documented.
    Get { endpoint: Endpoint },
    /// No token-free authenticated call exists: a 1-token chat request. It costs
    /// money, so the UI must label it and only run it when the owner clicks Test.
    MinimalChat,
    /// No way to test this kind yet (adapter not built).
    NotAvailable,
}

impl KeyTest {
    pub fn costs_money(self) -> bool {
        self == Self::MinimalChat
    }

    /// Short text for the UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::ModelsList => "Lists the account's models with the key.",
            Self::Get { .. } => "Reads account information with the key.",
            Self::MinimalChat => {
                "Sends a 1-token chat request. This is billed by the provider, so it only runs when you click Test."
            }
            Self::NotAvailable => "Testing is not available for this provider yet.",
        }
    }
}

/// How the gateway learns which models an account offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Discovery {
    /// GET this endpoint and parse the list.
    List { endpoint: Endpoint },
    /// The adapter's own discovery (Ollama, Anthropic, Bedrock).
    Native,
    /// No usable list: the owner enters model ids (or deployment names).
    Manual,
}

/// What the chat endpoint accepts. All `true` for most providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ChatFeatures {
    pub streaming: bool,
    pub tools: bool,
    pub images: bool,
    pub response_format: bool,
}

impl ChatFeatures {
    pub const FULL: Self = Self {
        streaming: true,
        tools: true,
        images: true,
        response_format: true,
    };
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderDescriptor {
    pub kind: ProviderKind,
    pub name: &'static str,
    pub protocol: Protocol,
    pub default_base_url: Option<&'static str>,
    /// Shape of the URL the owner must supply when there is no default,
    /// e.g. `https://{resource}.openai.azure.com/openai/v1`.
    pub base_url_template: Option<&'static str>,
    /// Regions or sites; picking one fills in the base URL.
    pub regions: &'static [Region],
    pub requires_api_key: bool,
    /// Runs on the user's own hardware: no per-token charge.
    pub local: bool,
    pub key_test: KeyTest,
    pub discovery: Discovery,
    pub chat: ChatFeatures,
    /// Plans or keys of this provider the app must not use; the UI shows it as a warning.
    pub plans_not_to_use: Option<&'static str>,
    /// An adapter exists: accounts of this kind can be added.
    pub adapter_ready: bool,
    pub notes: &'static str,
}

const MODELS: Endpoint = Endpoint::Relative("models");

impl ProviderDescriptor {
    /// A key-protected OpenAI-compatible cloud provider whose model list needs the key.
    pub(crate) const fn cloud(
        kind: ProviderKind,
        name: &'static str,
        url: &'static str,
        notes: &'static str,
    ) -> Self {
        Self {
            kind,
            name,
            protocol: Protocol::OpenAiChat,
            default_base_url: Some(url),
            base_url_template: None,
            regions: &[],
            requires_api_key: true,
            local: false,
            key_test: KeyTest::ModelsList,
            discovery: Discovery::List { endpoint: MODELS },
            chat: ChatFeatures::FULL,
            plans_not_to_use: None,
            adapter_ready: true,
            notes,
        }
    }

    /// An OpenAI-compatible server on the user's machine, no key.
    pub(crate) const fn local(
        kind: ProviderKind,
        name: &'static str,
        url: &'static str,
        notes: &'static str,
    ) -> Self {
        let mut d = Self::cloud(kind, name, url, notes);
        d.requires_api_key = false;
        d.local = true;
        d
    }
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 73] = [
        Self::Anthropic,
        Self::OpenAi,
        Self::Gemini,
        Self::Xai,
        Self::DeepSeek,
        Self::Mistral,
        Self::OpenRouter,
        Self::Together,
        Self::Fireworks,
        Self::Groq,
        Self::Perplexity,
        Self::Cohere,
        Self::HuggingFace,
        Self::Ollama,
        Self::LmStudio,
        Self::LlamaCpp,
        Self::LocalAi,
        Self::Vllm,
        Self::Custom,
        Self::Mock,
        Self::AzureFoundry,
        Self::Ai21,
        Self::Bedrock,
        Self::Watsonx,
        Self::NvidiaNim,
        Self::NvidiaNimSelfHosted,
        Self::Cerebras,
        Self::DeepInfra,
        Self::Novita,
        Self::SambaNova,
        Self::Hyperbolic,
        Self::SiliconFlow,
        Self::BaiduQianfan,
        Self::AlibabaModelStudio,
        Self::TencentHunyuan,
        Self::Zai,
        Self::Moonshot,
        Self::MiniMax,
        Self::AimlApi,
        Self::VercelAiGateway,
        Self::LiteLlm,
        Self::CloudflareWorkersAi,
        Self::Baseten,
        Self::Jan,
        Self::Gpt4All,
        Self::MetaModelApi,
        Self::Nebius,
        Self::Scaleway,
        Self::OvhCloud,
        Self::Ionos,
        Self::Upstage,
        Self::Reka,
        Self::Featherless,
        Self::Chutes,
        Self::Friendli,
        Self::Nscale,
        Self::Venice,
        Self::Requesty,
        Self::StepFun,
        Self::Pollinations,
        Self::Parasail,
        Self::InferenceNet,
        Self::NanoGpt,
        Self::GmiCloud,
        Self::VolcengineArk,
        Self::Llamafile,
        Self::KoboldCpp,
        Self::TextGenWebUi,
        Self::DockerModelRunner,
        Self::Lemonade,
        Self::FoundryLocal,
        Self::ChatGptPlan,
        Self::PairedDevice,
    ];

    /// A person's own consumer subscription, signed in to rather than keyed:
    /// only its owner may use it.
    pub fn is_personal_plan(self) -> bool {
        matches!(self, Self::ChatGptPlan)
    }

    /// The model runs on this very computer. A paired device's models are
    /// local too (own hardware, no charge), but the text leaves this machine.
    pub fn on_this_computer(self) -> bool {
        self != Self::PairedDevice && self.descriptor().local
    }

    /// A model server reached at an address on this computer or network.
    pub fn is_local_server(self) -> bool {
        self.on_this_computer() && self != Self::Mock
    }

    pub fn descriptor(self) -> ProviderDescriptor {
        cloud::descriptor(self)
            .or_else(|| hosts::descriptor(self))
            .or_else(|| local::descriptor(self))
            .or_else(|| more_hosts::descriptor(self))
            .or_else(|| more_local::descriptor(self))
            .expect("every provider kind has a descriptor")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_descriptor_and_networked_kinds_have_urls() {
        for k in ProviderKind::ALL {
            let d = k.descriptor();
            assert_eq!(d.kind, k);
            // The last two have no address of their own.
            if ![
                ProviderKind::Custom,
                ProviderKind::Mock,
                ProviderKind::PairedDevice,
            ]
            .contains(&k)
            {
                assert!(
                    d.default_base_url.is_some()
                        || d.base_url_template.is_some()
                        || !d.regions.is_empty(),
                    "{k:?} needs a default url, a template or regions"
                );
            }
            if let Some(u) = d.default_base_url {
                assert!(reqwest::Url::parse(u).is_ok(), "{k:?}: {u}");
            }
            for r in d.regions {
                assert!(reqwest::Url::parse(r.base_url).is_ok(), "{k:?}: {r:?}");
            }
        }
    }

    #[test]
    fn kinds_are_unique_and_serialise() {
        let mut names: Vec<String> = ProviderKind::ALL
            .iter()
            .map(|k| {
                serde_json::to_value(k)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
        for k in ProviderKind::ALL {
            let s = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<ProviderKind>(&s).unwrap(), k);
        }
    }

    #[test]
    fn local_providers_do_not_require_keys() {
        for k in ProviderKind::ALL {
            let d = k.descriptor();
            if d.local {
                assert!(!d.requires_api_key, "{k:?}");
                assert!(!d.key_test.costs_money(), "{k:?}");
            }
        }
    }

    /// GW-2/40: a public model list cannot be the key test.
    #[test]
    fn public_model_lists_are_not_key_tests() {
        use ProviderKind::*;
        for k in [
            HuggingFace,
            AimlApi,
            VercelAiGateway,
            DeepInfra,
            Novita,
            SambaNova,
            NvidiaNim,
            Ai21,
        ] {
            assert_ne!(k.descriptor().key_test, KeyTest::ModelsList, "{k:?}");
        }
        // GW-13: no models list means manual models.
        for k in [
            Zai,
            AlibabaModelStudio,
            Ai21,
            AzureFoundry,
            CloudflareWorkersAi,
        ] {
            assert_eq!(k.descriptor().discovery, Discovery::Manual, "{k:?}");
        }
        for k in [Zai, AlibabaModelStudio, Ai21, HuggingFace] {
            assert!(k.descriptor().key_test.costs_money(), "{k:?}");
        }
    }

    #[test]
    fn plans_the_app_must_not_use_are_flagged() {
        for k in [
            ProviderKind::Zai,
            ProviderKind::BaiduQianfan,
            ProviderKind::MiniMax,
        ] {
            assert!(k.descriptor().plans_not_to_use.is_some(), "{k:?}");
        }
    }
}
