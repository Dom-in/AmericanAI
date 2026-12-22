//! Maps a provider kind to its profile module. A kind without a profile
//! (Custom, Mock, Bedrock, or one not written yet) uses the generic rules.

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::catalog::ProviderKind;
use crate::error::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// A profile's model-list parser: `None` when the body is not its shape.
pub type ParseModels = fn(&Value) -> Option<Result<Vec<ModelInfo>, ProviderError>>;

/// The contract functions of one `profiles/<slug>.rs`.
pub struct Profile {
    pub slug: &'static str,
    pub classify: fn(u16, &str, Option<Duration>) -> Option<ProviderError>,
    pub parse_models: ParseModels,
    pub price: PriceSpec,
    pub adjust_request: fn(&str, &mut Value),
}

macro_rules! profile {
    ($m:ident) => {{
        static P: Profile = Profile {
            slug: stringify!($m),
            classify: super::$m::classify,
            parse_models: super::$m::parse_models,
            price: super::$m::PRICE,
            adjust_request: super::$m::adjust_request,
        };
        &P
    }};
}

/// The profile for `kind`, if one exists.
pub fn profile_for(kind: ProviderKind) -> Option<&'static Profile> {
    use ProviderKind::*;
    Some(match kind {
        Anthropic => profile!(anthropic),
        OpenAi => profile!(openai),
        Gemini => profile!(gemini),
        Xai => profile!(xai),
        DeepSeek => profile!(deepseek),
        Mistral => profile!(mistral),
        OpenRouter => profile!(openrouter),
        Together => profile!(together_ai),
        Fireworks => profile!(fireworks_ai),
        Groq => profile!(groq),
        Perplexity => profile!(perplexity),
        Cohere => profile!(cohere),
        HuggingFace => profile!(huggingface),
        Ollama => profile!(ollama),
        LmStudio => profile!(lm_studio),
        LlamaCpp => profile!(llama_cpp),
        LocalAi => profile!(localai),
        Vllm => profile!(vllm),
        AzureFoundry => profile!(azure_ai_foundry),
        Ai21 => profile!(ai21),
        Watsonx => profile!(ibm_watsonx_ai),
        NvidiaNim | NvidiaNimSelfHosted => profile!(nvidia_nim),
        Cerebras => profile!(cerebras),
        DeepInfra => profile!(deepinfra),
        Novita => profile!(novita),
        SambaNova => profile!(sambanova),
        Hyperbolic => profile!(hyperbolic),
        SiliconFlow => profile!(siliconflow),
        BaiduQianfan => profile!(baidu_qianfan),
        AlibabaModelStudio => profile!(alibaba_model_studio),
        TencentHunyuan => profile!(tencent_hunyuan),
        Zai => profile!(zai_zhipu),
        Moonshot => profile!(moonshot_kimi),
        MiniMax => profile!(minimax),
        AimlApi => profile!(aimlapi),
        VercelAiGateway => profile!(vercel_ai_gateway),
        LiteLlm => profile!(litellm),
        CloudflareWorkersAi => profile!(cloudflare_workers_ai),
        Baseten => profile!(baseten),
        Jan => profile!(jan),
        Gpt4All => profile!(gpt4all),
        ChatGptPlan => profile!(chatgpt_plan),
        Venice => profile!(venice),
        FoundryLocal => profile!(foundry_local),
        // Lists without prices, or with prices in an undocumented unit.
        MetaModelApi | Nebius | Scaleway | OvhCloud | Ionos | Upstage | Featherless | Chutes
        | Friendli | Requesty | StepFun | Pollinations | Parasail | NanoGpt | GmiCloud
        | VolcengineArk => profile!(price_unknown),
        // Reka, Inference.net and Nscale document their list prices in the
        // generic parser's units (USD per token in `pricing.prompt/completion`,
        // USD per million in `pricing.input/output`); local servers are unpriced.
        Bedrock | Custom | Mock | PairedDevice | Reka | InferenceNet | Nscale | Llamafile
        | KoboldCpp | TextGenWebUi | DockerModelRunner | Lemonade => return None,
    })
}

/// How prices in a kind's model list are read when the generic parser is
/// used. `None` keeps the generic field-name rules (OpenRouter-style
/// `pricing.prompt/completion` are USD per token, `pricing.input/output`
/// USD per million), which only apply to kinds without a profile.
pub fn price_spec(kind: Option<ProviderKind>) -> Option<PriceSpec> {
    kind.and_then(profile_for).map(|p| p.price)
}

/// Run the kind's `adjust_request`, if any.
pub fn adjust_request(kind: Option<ProviderKind>, model: &str, body: &mut Value) {
    if let Some(p) = kind.and_then(profile_for) {
        (p.adjust_request)(model, body);
    }
}

/// The kind's own model-list parser, if it has one that fits this response.
pub fn parse_models(
    kind: Option<ProviderKind>,
    json: &Value,
) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    kind.and_then(profile_for)
        .and_then(|p| (p.parse_models)(json))
}

/// Unknown-unit spec, for callers that must not store any price.
pub const NO_PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_module_is_wired() {
        // Each `pub mod <slug>;` in profiles/mod.rs that is a provider profile
        // must be reachable from `profile_for`.
        let wired: Vec<&str> = ProviderKind::ALL
            .iter()
            .filter_map(|k| profile_for(*k).map(|p| p.slug))
            .collect();
        let src = include_str!("mod.rs");
        for line in src.lines() {
            let Some(slug) = line
                .trim()
                .strip_prefix("pub mod ")
                .and_then(|s| s.strip_suffix(';'))
            else {
                continue;
            };
            if matches!(slug, "local_detect" | "dispatch") {
                continue; // helpers, not providers
            }
            assert!(
                wired.contains(&slug),
                "profiles/{slug}.rs is not wired in profiles/dispatch.rs::profile_for"
            );
        }
    }

    #[test]
    fn kinds_without_a_profile_fall_back() {
        assert!(profile_for(ProviderKind::Custom).is_none());
        assert!(price_spec(Some(ProviderKind::Custom)).is_none());
        let mut body = serde_json::json!({"model": "m", "temperature": 0.5});
        adjust_request(Some(ProviderKind::Custom), "m", &mut body);
        assert_eq!(body["temperature"], 0.5);
        assert!(parse_models(None, &serde_json::json!({"data": []})).is_none());
    }
}
