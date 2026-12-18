//! Catalogue of supported provider kinds.
//!
//! This is static knowledge about *how to talk to* a provider (protocol,
//! default endpoint, auth), never about which models exist: models are always
//! discovered live from the account.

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
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderDescriptor {
    pub kind: ProviderKind,
    pub name: &'static str,
    pub protocol: Protocol,
    pub default_base_url: Option<&'static str>,
    pub requires_api_key: bool,
    /// Runs on the user's own hardware: no per-token charge.
    pub local: bool,
    pub notes: &'static str,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 20] = [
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
    ];

    pub fn descriptor(self) -> ProviderDescriptor {
        use Protocol::*;
        let (name, protocol, url, key, local, notes): (_, _, Option<&'static str>, _, _, _) =
            match self {
                Self::Anthropic => (
                    "Anthropic",
                    AnthropicMessages,
                    Some("https://api.anthropic.com"),
                    true,
                    false,
                    "Claude API. A Claude.ai consumer subscription does not include API access; use a Console API key.",
                ),
                Self::OpenAi => (
                    "OpenAI",
                    OpenAiChat,
                    Some("https://api.openai.com/v1"),
                    true,
                    false,
                    "OpenAI Platform API key. A ChatGPT subscription does not include API access.",
                ),
                Self::Gemini => (
                    "Google Gemini",
                    OpenAiChat,
                    Some("https://generativelanguage.googleapis.com/v1beta/openai"),
                    true,
                    false,
                    "Gemini API key from Google AI Studio, via Google's OpenAI-compatible endpoint.",
                ),
                Self::Xai => (
                    "xAI (Grok)",
                    OpenAiChat,
                    Some("https://api.x.ai/v1"),
                    true,
                    false,
                    "xAI API key.",
                ),
                Self::DeepSeek => (
                    "DeepSeek",
                    OpenAiChat,
                    Some("https://api.deepseek.com/v1"),
                    true,
                    false,
                    "DeepSeek platform API key.",
                ),
                Self::Mistral => (
                    "Mistral",
                    OpenAiChat,
                    Some("https://api.mistral.ai/v1"),
                    true,
                    false,
                    "Mistral La Plateforme API key.",
                ),
                Self::OpenRouter => (
                    "OpenRouter",
                    OpenAiChat,
                    Some("https://openrouter.ai/api/v1"),
                    true,
                    false,
                    "Aggregator for many vendors including Meta Llama and Qwen. Reports pricing and context per model.",
                ),
                Self::Together => (
                    "Together AI",
                    OpenAiChat,
                    Some("https://api.together.xyz/v1"),
                    true,
                    false,
                    "Hosts open-weight models (Llama, Qwen, DeepSeek...).",
                ),
                Self::Fireworks => (
                    "Fireworks AI",
                    OpenAiChat,
                    Some("https://api.fireworks.ai/inference/v1"),
                    true,
                    false,
                    "Hosts open-weight models.",
                ),
                Self::Groq => (
                    "Groq",
                    OpenAiChat,
                    Some("https://api.groq.com/openai/v1"),
                    true,
                    false,
                    "Low-latency inference for open-weight models.",
                ),
                Self::Perplexity => (
                    "Perplexity",
                    OpenAiChat,
                    Some("https://api.perplexity.ai"),
                    true,
                    false,
                    "Search-grounded models. Model listing may be unavailable: add model ids manually.",
                ),
                Self::Cohere => (
                    "Cohere",
                    OpenAiChat,
                    Some("https://api.cohere.ai/compatibility/v1"),
                    true,
                    false,
                    "Via Cohere's OpenAI compatibility API.",
                ),
                Self::HuggingFace => (
                    "Hugging Face",
                    OpenAiChat,
                    Some("https://router.huggingface.co/v1"),
                    true,
                    false,
                    "Inference Providers router, using a Hugging Face access token.",
                ),
                Self::Ollama => (
                    "Ollama",
                    Ollama,
                    Some("http://localhost:11434"),
                    false,
                    true,
                    "Local models served by Ollama.",
                ),
                Self::LmStudio => (
                    "LM Studio",
                    OpenAiChat,
                    Some("http://localhost:1234/v1"),
                    false,
                    true,
                    "LM Studio local server (enable it in the Developer tab).",
                ),
                Self::LlamaCpp => (
                    "llama.cpp",
                    OpenAiChat,
                    Some("http://localhost:8080/v1"),
                    false,
                    true,
                    "llama-server from llama.cpp.",
                ),
                Self::LocalAi => (
                    "LocalAI",
                    OpenAiChat,
                    Some("http://localhost:8080/v1"),
                    false,
                    true,
                    "LocalAI server.",
                ),
                Self::Vllm => (
                    "vLLM",
                    OpenAiChat,
                    Some("http://localhost:8000/v1"),
                    false,
                    true,
                    "vLLM OpenAI-compatible server (self-hosted).",
                ),
                Self::Custom => (
                    "Custom (OpenAI-compatible)",
                    OpenAiChat,
                    None,
                    false,
                    false,
                    "Any endpoint implementing the OpenAI Chat Completions API.",
                ),
                Self::Mock => (
                    "Mock (offline test provider)",
                    Mock,
                    None,
                    false,
                    true,
                    "Deterministic in-process provider. Returns scripted or echoed responses; never contacts a network.",
                ),
            };
        ProviderDescriptor {
            kind: self,
            name,
            protocol,
            default_base_url: url,
            requires_api_key: key,
            local,
            notes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_descriptor_and_networked_kinds_have_urls() {
        for k in ProviderKind::ALL {
            let d = k.descriptor();
            if !matches!(k, ProviderKind::Custom | ProviderKind::Mock) {
                assert!(d.default_base_url.is_some(), "{k:?} needs a default url");
            }
        }
    }

    #[test]
    fn local_providers_do_not_require_keys() {
        for k in ProviderKind::ALL {
            let d = k.descriptor();
            if d.local {
                assert!(!d.requires_api_key, "{k:?}");
            }
        }
    }
}
