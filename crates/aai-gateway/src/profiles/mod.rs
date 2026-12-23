//! Per-provider behaviour that cannot be shared: how each provider reports
//! errors, which units its prices use, how its model list is shaped, and
//! which request fields it rejects.
//!
//! Every provider gets one file in this folder, `profiles/<slug>.rs`, with
//! the same small set of pure functions (see `CONTRACT` below). The generic
//! rules in `error.rs` and `providers/openai_compat.rs` stay the fallback: a
//! profile function returns `None` when it has nothing provider-specific to
//! say. Facts in each profile come from `docs/integrations/providers/<slug>.md`
//! and cite it.
//!
//! CONTRACT for `profiles/<slug>.rs` (all functions pure, no I/O):
//!
//! ```ignore
//! /// Provider-specific error classification. `None` = use the generic rules.
//! pub fn classify(status: u16, body: &str, retry_after: Option<std::time::Duration>)
//!     -> Option<crate::ProviderError>;
//!
//! /// Parse this provider's model list response. `None` = the generic parser fits.
//! pub fn parse_models(json: &serde_json::Value)
//!     -> Option<Result<Vec<crate::types::ModelInfo>, crate::ProviderError>>;
//!
//! /// How prices in this provider's model list are expressed.
//! pub const PRICE: PriceSpec;
//!
//! /// Remove or rewrite request-body fields this provider or model rejects.
//! pub fn adjust_request(model: &str, body: &mut serde_json::Value);
//! ```
//!
//! The dispatcher (`profile_for`) is added by the gateway core owner; profile
//! files only add their own `pub mod <slug>;` line below.

/// Unit in which a provider's model list states prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceUnit {
    PerToken,
    PerThousandTokens,
    PerMillionTokens,
    /// xAI style: cents per 100 million tokens.
    CentsPerHundredMillionTokens,
    /// The provider's unit is not documented: never store a price.
    Unknown,
}

/// Currency of a provider's prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceCurrency {
    Usd,
    Cny,
}

/// How a provider's prices are expressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceSpec {
    pub unit: PriceUnit,
    pub currency: PriceCurrency,
}

impl PriceSpec {
    /// Convert one listed price to US dollars per million tokens. `None` when
    /// the unit is unknown or the currency is not USD (no exchange rates are
    /// invented here; the catalogue keeps the original currency instead).
    pub fn usd_per_million(&self, listed: f64) -> Option<f64> {
        if self.currency != PriceCurrency::Usd || !listed.is_finite() || listed < 0.0 {
            return None;
        }
        match self.unit {
            PriceUnit::PerToken => Some(listed * 1_000_000.0),
            PriceUnit::PerThousandTokens => Some(listed * 1_000.0),
            PriceUnit::PerMillionTokens => Some(listed),
            PriceUnit::CentsPerHundredMillionTokens => Some(listed / 100.0 / 100.0),
            PriceUnit::Unknown => None,
        }
    }
}

// Dispatcher (gateway core): kind -> profile. A new profile also needs its
// line in `dispatch.rs::profile_for`; a test checks that none is missed.
mod dispatch;
pub use dispatch::{NO_PRICE, Profile, adjust_request, parse_models, price_spec, profile_for};

// Provider profiles: one line each, added by the profile owners.
pub mod ai21;
pub mod aimlapi;
pub mod alibaba_model_studio;
pub mod anthropic;
pub mod azure_ai_foundry;
pub mod baidu_qianfan;
pub mod baseten;
pub mod cerebras;
pub mod chatgpt_plan;
pub mod cloudflare_workers_ai;
pub mod cohere;
pub mod deepinfra;
pub mod deepseek;
pub mod fireworks_ai;
pub mod foundry_local;
pub mod gemini;
pub mod gpt4all;
pub mod groq;
pub mod huggingface;
pub mod hyperbolic;
pub mod ibm_watsonx_ai;
pub mod jan;
pub mod litellm;
pub mod llama_cpp;
pub mod lm_studio;
mod local_common;
pub mod local_detect;
mod local_probe;
pub mod localai;
pub mod minimax;
pub mod mistral;
pub mod moonshot_kimi;
pub mod novita;
pub mod nvidia_nim;
pub mod ollama;
pub mod openai;
pub mod openrouter;
pub mod perplexity;
pub mod price_unknown;
pub mod sambanova;
pub mod siliconflow;
pub mod tencent_hunyuan;
pub mod together_ai;
pub mod venice;
pub mod vercel_ai_gateway;
pub mod vllm;
pub mod xai;
pub mod zai_zhipu;

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn unit_conversions() {
        let usd = |unit| PriceSpec {
            unit,
            currency: PriceCurrency::Usd,
        };
        assert!(close(
            usd(PriceUnit::PerToken).usd_per_million(0.000002),
            2.0
        ));
        assert!(close(
            usd(PriceUnit::PerThousandTokens).usd_per_million(0.002),
            2.0
        ));
        assert!(close(
            usd(PriceUnit::PerMillionTokens).usd_per_million(2.0),
            2.0
        ));
        assert!(close(
            usd(PriceUnit::CentsPerHundredMillionTokens).usd_per_million(20_000.0),
            2.0
        ));
        assert_eq!(usd(PriceUnit::Unknown).usd_per_million(2.0), None);
        assert_eq!(usd(PriceUnit::PerToken).usd_per_million(-1.0), None);
        let cny = PriceSpec {
            unit: PriceUnit::PerThousandTokens,
            currency: PriceCurrency::Cny,
        };
        assert_eq!(cny.usd_per_million(0.004), None);
    }
}
