//! Prompt caching: what each provider offers, and where the Anthropic
//! adapter puts its cache breakpoints.
//!
//! Values come from provider documentation:
//! - Anthropic: at most 4 `cache_control` breakpoints per request; the
//!   minimum cacheable prefix depends on the model (512 to 4096 tokens).
//!   A shorter prefix is simply not cached; it is not an error.
//! - OpenAI: prompts of 1024 tokens or more are cached automatically; the
//!   cached part is reported as `prompt_tokens_details.cached_tokens`.
//! - DeepSeek: context caching is automatic, in 64-token units; the hit is
//!   reported as `prompt_cache_hit_tokens`.
//! - Amazon Bedrock (Converse): `cachePoint` checkpoints, at most 4, for
//!   the models in its documented table (see `providers/bedrock/cache.rs`).
//!
//! Every other provider is `None` (not known), never a guess.

use crate::catalog::ProviderKind;
use serde::{Deserialize, Serialize};

/// What a provider offers for prompt caching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CacheCapability {
    /// No caching, or not known.
    #[default]
    None,
    /// Provider caches identical prefixes on its own (OpenAI, DeepSeek...).
    AutomaticPrefix { min_prefix_tokens: u32 },
    /// Caller marks breakpoints (Anthropic-style), at most `max_breakpoints`,
    /// each covering a prefix of at least `min_tokens`.
    ExplicitBreakpoints {
        max_breakpoints: u8,
        min_tokens: u32,
    },
}

/// Where a cache breakpoint closes a prefix, in the neutral request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum BreakpointAt {
    /// After the system prompt.
    System,
    /// After the last tool schema: the end of the fully static prefix.
    Tools,
    /// After `messages[index]` of the request.
    Message { index: usize },
}

/// Anthropic's documented minimum cacheable prefix for a model id. Unknown
/// ids get the largest documented minimum (4096), so nothing is promised
/// that the model may not deliver.
pub fn anthropic_min_cache_tokens(model: &str) -> u32 {
    let m = model.to_ascii_lowercase();
    let has = |s: &str| m.contains(s);
    if has("opus-4-6") || has("opus-4-5") || has("haiku-4-5") {
        4096
    } else if has("opus-4-7") || has("mythos-preview") || has("haiku-3-5") {
        2048
    } else if has("opus-5")
        || has("fable")
        || has("mythos-5")
        || has("sonnet-5-5")
        || has("haiku-5-5")
    {
        512
    } else if has("opus-4-8")
        || has("sonnet-5")
        || has("sonnet-4")
        || has("opus-4-1")
        || has("opus-4")
    {
        1024
    } else {
        4096
    }
}

/// The caching a provider offers for `model`.
pub fn cache_capability(kind: ProviderKind, model: &str) -> CacheCapability {
    match kind {
        ProviderKind::Anthropic => CacheCapability::ExplicitBreakpoints {
            max_breakpoints: 4,
            min_tokens: anthropic_min_cache_tokens(model),
        },
        ProviderKind::OpenAi => CacheCapability::AutomaticPrefix {
            min_prefix_tokens: 1024,
        },
        ProviderKind::DeepSeek => CacheCapability::AutomaticPrefix {
            min_prefix_tokens: 64,
        },
        ProviderKind::Bedrock => {
            crate::providers::bedrock::cache::support(model).map_or(CacheCapability::None, |s| {
                CacheCapability::ExplicitBreakpoints {
                    max_breakpoints: 4,
                    min_tokens: s.min_tokens,
                }
            })
        }
        _ => CacheCapability::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_minimums_follow_the_documented_table() {
        assert_eq!(anthropic_min_cache_tokens("claude-opus-5-5"), 512);
        assert_eq!(anthropic_min_cache_tokens("claude-sonnet-5-5"), 512);
        assert_eq!(anthropic_min_cache_tokens("claude-sonnet-5"), 1024);
        assert_eq!(anthropic_min_cache_tokens("claude-sonnet-4-6"), 1024);
        assert_eq!(anthropic_min_cache_tokens("claude-opus-4-7"), 2048);
        assert_eq!(anthropic_min_cache_tokens("claude-haiku-4-5"), 4096);
        assert_eq!(anthropic_min_cache_tokens("something-new"), 4096);
    }

    #[test]
    fn unknown_providers_report_no_cache() {
        assert_eq!(
            cache_capability(ProviderKind::Mistral, "m"),
            CacheCapability::None
        );
        assert_eq!(
            cache_capability(ProviderKind::Bedrock, "meta.llama3-70b-instruct-v1:0"),
            CacheCapability::None
        );
        assert_eq!(
            cache_capability(ProviderKind::Bedrock, "us.anthropic.claude-opus-4-7"),
            CacheCapability::ExplicitBreakpoints {
                max_breakpoints: 4,
                min_tokens: 4096
            }
        );
        assert!(matches!(
            cache_capability(ProviderKind::Anthropic, "claude-opus-5-5"),
            CacheCapability::ExplicitBreakpoints {
                max_breakpoints: 4,
                min_tokens: 512
            }
        ));
    }
}
