//! How hard a model thinks before it answers, where its provider lets the
//! caller choose.
//!
//! A level is offered only when the provider's own model list reports it, or
//! when the provider's documentation names that model and level. Everything
//! else is "not known": [`support`] returns `None` and no level is sent.
//! An unset level ([`ChatRequest::effort`] is `None`) sends nothing, so the
//! provider's default applies, exactly as before levels existed.
//!
//! Sources, all read on 2026-12-20:
//! - Anthropic: <https://platform.claude.com/docs/en/build-with-claude/effort>
//!   and the `capabilities.effort` object of
//!   <https://platform.claude.com/docs/en/api/models/list>
//! - Amazon Bedrock: `OutputConfig.effort`,
//!   <https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_OutputConfig.html>
//! - OpenAI: <https://developers.openai.com/api/docs/guides/reasoning>, the
//!   model pages, and for tools
//!   <https://developers.openai.com/api/docs/guides/migrate-to-responses>
//! - Gemini: <https://aistudio.google.com/docs/openai>
//! - xAI: <https://docs.grok.com/docs/guides/reasoning>
//! - DeepSeek: <https://api-docs.deepseek.com/guides/thinking_mode> and
//!   <https://api-docs.deepseek.com/api/list-models>
//! - Groq: <https://console.groq.com/docs/reasoning>
//! - OpenRouter: <https://openrouter.ai/docs/guides/best-practices/reasoning-tokens>
//! - Ollama: <https://docs.ollama.com/capabilities/thinking>

use crate::catalog::ProviderKind;
use crate::providers::claude_version;
pub use aai_core::effort::{Effort, EffortSupport, EffortUse, fit};
use serde_json::{Value, json};

use crate::types::ChatRequest;

use Effort::{High, Low, Max, Medium, Minimal, Xhigh};

/// The levels `model` accepts on this provider, or `None` when that is not
/// known. `details` is the model's entry in the provider's own list
/// ([`crate::ModelInfo::details`]); `tools`: the request offers tools.
pub fn support(
    kind: ProviderKind,
    model: &str,
    details: &Value,
    tools: bool,
) -> Option<EffortSupport> {
    match kind {
        ProviderKind::Anthropic => anthropic(model, details),
        // "When extended thinking is disabled, the effort level is capped at
        // `high`": whether it is on differs by model, so no more is offered.
        ProviderKind::Bedrock => {
            let s = claude_documented(model)?;
            EffortSupport::new(s.levels.into_iter().filter(|l| *l <= High), s.default)
        }
        ProviderKind::OpenAi => openai(model, tools),
        ProviderKind::Gemini => gemini(model),
        ProviderKind::Xai => {
            let caps = &details["capabilities"];
            reported(&caps["reasoning_effort"], &caps["default_reasoning_effort"])
                .or_else(|| xai(model))
        }
        ProviderKind::DeepSeek => {
            let e = &details["effort"];
            reported(&e["supported_levels"], &e["default_level"]).or_else(|| match model {
                "deepseek-flash" | "deepseek-v4-pro" => {
                    EffortSupport::new([Low, High, Max], Some(High))
                }
                _ => None,
            })
        }
        ProviderKind::Groq => match model {
            "openai/gpt-oss-20b" | "openai/gpt-oss-120b" => {
                EffortSupport::new([Low, Medium, High], None)
            }
            "meta-models/muse-spark-open" => {
                EffortSupport::new([Low, Medium, High, Xhigh], Some(Xhigh))
            }
            _ => None,
        },
        ProviderKind::OpenRouter => openrouter(details),
        // `/api/show`: "values" holds booleans for on/off models and names
        // for models with levels. Only the names are levels.
        ProviderKind::Ollama => {
            let t = &details["thinking"];
            reported(&t["values"], &t["default"])
        }
        // The test provider has no vendor: it states its levels itself.
        ProviderKind::Mock => {
            let e = &details["effort"];
            reported(&e["supported_levels"], &e["default_level"])
        }
        _ => None,
    }
}

/// Put `effort` into a Chat Completions body the way `kind` names it.
pub(crate) fn write_openai_style(kind: Option<ProviderKind>, effort: Effort, body: &mut Value) {
    if kind == Some(ProviderKind::OpenRouter) {
        body["reasoning"] = json!({ "effort": effort });
    } else {
        body["reasoning_effort"] = json!(effort);
    }
}

/// The output limit a request with this level and no `max_tokens` of its
/// own may use. The Anthropic adapter sends it as `max_tokens`: the limit
/// covers thinking and answer together, and Anthropic asks for "a large
/// `max_tokens`" at `high` and above, so the usual default would cut answers
/// off. Every Claude model with levels allows 64,000 or more
/// (<https://platform.claude.com/docs/en/models/overview>, "Max output").
///
/// Budget checks price the output with this same value, for every provider:
/// a model that thinks this hard may write that much even where the adapter
/// sends no limit, and an estimate must never be lower than what is sent.
pub fn output_limit(effort: Option<Effort>) -> Option<u32> {
    match effort {
        Some(High) => Some(32_000),
        Some(Xhigh | Max) => Some(64_000),
        _ => None,
    }
}

/// What the Anthropic adapter sends as `max_tokens` when nothing else sets
/// it: Anthropic requires the field.
pub const ANTHROPIC_DEFAULT_MAX_TOKENS: u32 = 8192;

/// The output limit `kind`'s adapter puts in the request body for `req`, or
/// `None` when it sends none. The Anthropic adapter encodes exactly this.
pub fn sent_output_limit(kind: ProviderKind, req: &ChatRequest) -> Option<u32> {
    // A ChatGPT plan takes no output limit: its adapter drops `max_tokens`
    // (OpenAI lists it as unsupported), so nothing holds the answer to it.
    if kind == ProviderKind::ChatGptPlan {
        return None;
    }
    req.max_tokens.or_else(|| match kind {
        ProviderKind::Anthropic => {
            Some(output_limit(req.effort).unwrap_or(ANTHROPIC_DEFAULT_MAX_TOKENS))
        }
        _ => None,
    })
}

/// The output tokens a budget or routing check counts for `req` on `kind`:
/// the limit the adapter sends; else, with no limit sent, what the level
/// allows; else `default`. Never less than what is sent.
pub fn counted_output(kind: ProviderKind, req: &ChatRequest, default: u32) -> u32 {
    sent_output_limit(kind, req)
        .or_else(|| output_limit(req.effort))
        .unwrap_or(default)
}

/// The output limit set on a request when a spending cap or a routing cost
/// ceiling applies and nothing else set one, so the estimate is a true
/// ceiling: what the level allows, else this.
pub const CAPPED_DEFAULT_MAX_TOKENS: u32 = 8192;

/// The output limit to send under a spending cap or a routing cost ceiling:
/// `None` when the request already sets its own (it is left as it is);
/// otherwise what the level allows, else [`CAPPED_DEFAULT_MAX_TOKENS`],
/// lowered to the model's own output limit when that is known and smaller.
/// Lowering only, so the number counted for it stays a ceiling.
pub fn capped_output_limit(req: &ChatRequest, model_max: Option<u32>) -> Option<u32> {
    if req.max_tokens.is_some() {
        return None;
    }
    let limit = output_limit(req.effort).unwrap_or(CAPPED_DEFAULT_MAX_TOKENS);
    Some(match model_max {
        Some(max) if max > 0 => limit.min(max),
        _ => limit,
    })
}

/// `req` with [`capped_output_limit`] set as its `max_tokens`. Every adapter
/// sends `max_tokens` as its provider's output limit.
pub fn with_capped_output(req: &ChatRequest, model_max: Option<u32>) -> Option<ChatRequest> {
    capped_output_limit(req, model_max).map(|limit| ChatRequest {
        max_tokens: Some(limit),
        ..req.clone()
    })
}

/// Levels from a provider's list of names. Unknown names are left out.
fn reported(levels: &Value, default: &Value) -> Option<EffortSupport> {
    let levels = levels.as_array()?;
    EffortSupport::new(
        levels.iter().filter_map(|l| Effort::parse(l.as_str()?)),
        default.as_str().and_then(Effort::parse),
    )
}

fn anthropic(model: &str, details: &Value) -> Option<EffortSupport> {
    let effort = &details["capabilities"]["effort"];
    let Some(listed) = effort["supported"].as_bool() else {
        return claude_documented(model);
    };
    if !listed {
        return None;
    }
    EffortSupport::new(
        Effort::ALL
            .into_iter()
            .filter(|l| effort[l.as_str()]["supported"].as_bool() == Some(true)),
        claude_default(model),
    )
}

/// "Claude 4.7 and later models support both levels [max, xhigh]. The only
/// other models that support `max` are Claude Mythos Preview, Claude Opus
/// 4.6, and Claude Sonnet 4.6." Opus 4.5 supports the first three; no other
/// older model is on the page.
fn claude_documented(model: &str) -> Option<EffortSupport> {
    let id = model.to_ascii_lowercase();
    let id = &id[id.find("claude-")?..];
    let base = [Low, Medium, High];
    let default = claude_default(id);
    if id.starts_with("claude-mythos-preview") {
        return EffortSupport::new(base.into_iter().chain([Max]), default);
    }
    match claude_version(id)? {
        v if v >= (4, 7) => EffortSupport::new(base.into_iter().chain([Xhigh, Max]), default),
        (4, 6) => EffortSupport::new(base.into_iter().chain([Max]), default),
        (4, 5) if id.contains("opus") => EffortSupport::new(base, default),
        _ => None,
    }
}

/// "The following models default to `medium`: Claude Opus 5.5, Claude Haiku
/// 5.5. Every other model that supports effort defaults to `high`."
fn claude_default(model: &str) -> Option<Effort> {
    let medium = ["opus-5-5", "haiku-5-5"].iter().any(|m| model.contains(m));
    Some(if medium { Medium } else { High })
}

/// Whether `model` is `id` itself or a dated snapshot of it
/// (`gpt-5.4-2026-03-05`), never another model that starts the same.
fn is_model(model: &str, id: &str) -> bool {
    model.strip_prefix(id).is_some_and(|rest| {
        rest.is_empty()
            || (rest.len() >= 5
                && rest.starts_with('-')
                && rest.chars().all(|c| c == '-' || c.is_ascii_digit()))
    })
}

/// Chat Completions, the API the adapter speaks. "Starting with GPT-5.4,
/// Chat Completions does not support tool calling with `reasoning_effort`
/// values other than `none`", so with tools only GPT-5 has levels.
fn openai(model: &str, tools: bool) -> Option<EffortSupport> {
    let is = |ids: &[&str]| ids.iter().any(|id| is_model(model, id));
    if is(&["gpt-5"]) {
        return EffortSupport::new([Minimal, Low, Medium, High], Some(Medium));
    }
    if tools {
        return None;
    }
    if is(&["gpt-5.4"]) {
        // Its documented default is `none`, which is not a level.
        EffortSupport::new([Low, Medium, High, Xhigh], None)
    } else if is(&["gpt-5.5", "gpt-6.3-astra"]) {
        // GPT-6.3 Astra takes `max` only in the Responses API.
        EffortSupport::new([Low, Medium, High, Xhigh], Some(Medium))
    } else if is(&[
        "gpt-5.6",
        "gpt-5.6-sol",
        "gpt-6-luna",
        "gpt-6.1-terra",
        "gpt-6.2-sol",
    ]) {
        EffortSupport::new([Low, Medium, High, Xhigh, Max], Some(Medium))
    } else {
        None
    }
}

/// The mapping table of the OpenAI-compatible endpoint. For 2.5 models
/// `minimal` and `low` are the same budget (1,024), so only `low` is offered.
fn gemini(model: &str) -> Option<EffortSupport> {
    let m = model.strip_prefix("models/").unwrap_or(model);
    let m = m.strip_suffix("-preview").unwrap_or(m);
    let is = |ids: &[&str]| ids.iter().any(|id| is_model(m, id));
    let levels: &[Effort] = if is(&[
        "gemini-2.5-pro",
        "gemini-2.5-flash",
        "gemini-2.5-flash-lite",
    ]) {
        &[Low, Medium, High]
    } else if is(&["gemini-3-flash", "gemini-3.1-flash-lite"]) {
        &[Minimal, Low, Medium, High]
    } else if is(&["gemini-helium"]) {
        &[Minimal, Low, Medium, High, Xhigh]
    } else if is(&["gemini-4-neon", "gemini-4-hydrogen"]) {
        &[Low, Medium, High, Xhigh]
    } else {
        return None;
    };
    EffortSupport::new(levels.iter().copied(), None)
}

fn xai(model: &str) -> Option<EffortSupport> {
    match model {
        "grok-4.7" | "grok-4.6" => EffortSupport::new([Low, Medium, High, Xhigh], Some(High)),
        "grok-4.5" => EffortSupport::new([Low, Medium, High], Some(High)),
        "grok-4.3" => EffortSupport::new([Low, Medium], Some(Low)),
        _ => None,
    }
}

/// "When `null`, all gateway effort values are accepted. When omitted, the
/// model does not expose effort selection."
fn openrouter(details: &Value) -> Option<EffortSupport> {
    let r = details["reasoning"].as_object()?;
    let levels = r.get("supported_efforts")?;
    let default = r.get("default_effort").unwrap_or(&Value::Null);
    if levels.is_null() {
        return EffortSupport::new(Effort::ALL, default.as_str().and_then(Effort::parse));
    }
    reported(levels, default)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(kind: ProviderKind, model: &str, details: Value, tools: bool) -> Vec<Effort> {
        support(kind, model, &details, tools).map_or(vec![], |s| s.levels)
    }

    fn documented(kind: ProviderKind, model: &str) -> Vec<Effort> {
        levels(kind, model, Value::Null, false)
    }

    /// Every adapter's body carries exactly the limit that is counted.
    #[test]
    fn each_adapter_sends_the_output_limit_that_is_counted() {
        use crate::providers::OpenAiCompatProvider;
        use crate::providers::bedrock::convert;
        let req = |effort, max_tokens| ChatRequest {
            model: "claude-opus-5-5".into(),
            messages: vec![crate::types::Message::user("q")],
            effort,
            max_tokens,
            ..Default::default()
        };
        let openai = |kind| {
            OpenAiCompatProvider::new(reqwest::Client::new(), "http://x/v1", None).kind(kind)
        };
        let cases = [None, Some(Low), Some(High), Some(Max)]
            .into_iter()
            .flat_map(|e| [(e, None), (e, Some(700))]);
        for (effort, own) in cases {
            let r = req(effort, own);
            let sent = |kind| sent_output_limit(kind, &r).map(|n| json!(n));
            let body = crate::providers::AnthropicProvider::encode(&r, false);
            assert_eq!(
                Some(body["max_tokens"].clone()),
                sent(ProviderKind::Anthropic)
            );
            for kind in [
                ProviderKind::OpenAi,
                ProviderKind::Ollama,
                ProviderKind::DeepSeek,
            ] {
                let body = openai(kind).encode(&r, false);
                assert_eq!(body.get("max_tokens").cloned(), sent(kind), "{kind:?}");
            }
            let body = convert::encode(&r).unwrap();
            assert_eq!(
                body["inferenceConfig"].get("maxTokens").cloned(),
                sent(ProviderKind::Bedrock)
            );
            // What is counted is never less than what is sent.
            for kind in [
                ProviderKind::Anthropic,
                ProviderKind::OpenAi,
                ProviderKind::Bedrock,
            ] {
                let counted = counted_output(kind, &r, 1024);
                assert!(sent_output_limit(kind, &r).is_none_or(|s| counted == s));
                if own.is_none() {
                    assert!(counted >= output_limit(effort).unwrap_or(0), "{kind:?}");
                }
            }
        }
        assert_eq!(
            sent_output_limit(ProviderKind::Anthropic, &req(None, None)),
            Some(8192)
        );
        assert_eq!(
            counted_output(ProviderKind::Anthropic, &req(None, None), 1024),
            8192
        );
        assert_eq!(
            counted_output(ProviderKind::OpenAi, &req(Some(Max), None), 1024),
            64_000
        );
        assert_eq!(
            counted_output(ProviderKind::OpenAi, &req(None, None), 1024),
            1024
        );
    }

    /// A ChatGPT plan's adapter drops `max_tokens`, so no limit is sent there
    /// even when the request sets one.
    #[test]
    fn a_chatgpt_plan_is_sent_no_output_limit() {
        let req = ChatRequest {
            model: "some-model".into(),
            messages: vec![crate::types::Message::user("q")],
            max_tokens: Some(4096),
            ..Default::default()
        };
        assert_eq!(sent_output_limit(ProviderKind::ChatGptPlan, &req), None);
        assert_eq!(sent_output_limit(ProviderKind::OpenAi, &req), Some(4096));
    }

    /// Under a cap or a cost ceiling every adapter sends the set limit, and
    /// that is the number counted.
    #[test]
    fn a_capped_request_sends_and_counts_one_limit_in_every_adapter() {
        use crate::providers::OpenAiCompatProvider;
        use crate::providers::bedrock::convert;
        let req = |effort, max_tokens| ChatRequest {
            model: "some-model".into(),
            messages: vec![crate::types::Message::user("q")],
            effort,
            max_tokens,
            ..Default::default()
        };
        let openai = |kind| {
            OpenAiCompatProvider::new(reqwest::Client::new(), "http://x/v1", None).kind(kind)
        };
        let cases = [
            (None, None, 8192),
            (Some(Low), None, 8192),
            (Some(High), None, 32_000),
            (Some(Max), None, 64_000),
            (Some(Max), Some(16_000), 16_000),
            (None, Some(4096), 4096),
        ];
        for (effort, model_max, want) in cases {
            let capped = with_capped_output(&req(effort, None), model_max).unwrap();
            assert_eq!(capped.max_tokens, Some(want), "{effort:?} {model_max:?}");
            let body = crate::providers::AnthropicProvider::encode(&capped, false);
            assert_eq!(body["max_tokens"], json!(want));
            for kind in [
                ProviderKind::OpenAi,
                ProviderKind::Ollama,
                ProviderKind::DeepSeek,
            ] {
                let body = openai(kind).encode(&capped, false);
                assert_eq!(body.get("max_tokens"), Some(&json!(want)), "{kind:?}");
            }
            let body = convert::encode(&capped).unwrap();
            assert_eq!(body["inferenceConfig"]["maxTokens"], json!(want));
            for kind in [
                ProviderKind::Anthropic,
                ProviderKind::OpenAi,
                ProviderKind::Ollama,
                ProviderKind::DeepSeek,
                ProviderKind::Bedrock,
            ] {
                assert_eq!(counted_output(kind, &capped, 1024), want, "{kind:?}");
            }
        }
        // A request's own limit is left as it is.
        assert!(with_capped_output(&req(Some(Max), Some(700)), None).is_none());
    }

    #[test]
    fn anthropic_reports_its_levels_and_the_report_wins() {
        let yes = json!({"supported": true});
        let no = json!({"supported": false});
        let caps = |effort: Value| json!({"capabilities": {"effort": effort}});
        let d = caps(
            json!({"supported": true, "low": yes, "medium": yes, "high": yes,
            "max": no, "xhigh": null}),
        );
        // The report names three levels although the table would say five.
        let s = support(ProviderKind::Anthropic, "claude-opus-5-5", &d, true).unwrap();
        assert_eq!(s.levels, [Low, Medium, High]);
        assert_eq!(s.default, Some(Medium));
        let none =
            caps(json!({"supported": false, "low": no, "medium": no, "high": no, "max": no}));
        assert!(support(ProviderKind::Anthropic, "claude-opus-5-5", &none, true).is_none());
    }

    #[test]
    fn claude_models_without_a_report_follow_the_documented_table() {
        let of = |m| documented(ProviderKind::Anthropic, m);
        for m in [
            "claude-opus-5-5",
            "claude-haiku-5-5",
            "claude-fable-5",
            "claude-opus-4-7",
        ] {
            assert_eq!(of(m), [Low, Medium, High, Xhigh, Max], "{m}");
        }
        for m in [
            "claude-opus-4-6",
            "claude-sonnet-4-6",
            "claude-mythos-preview",
        ] {
            assert_eq!(of(m), [Low, Medium, High, Max], "{m}");
        }
        assert_eq!(of("claude-opus-4-5-20251101"), [Low, Medium, High]);
        for m in [
            "claude-sonnet-4-5-20250929",
            "claude-haiku-4-5",
            "claude-3-5-sonnet-20241022",
            "claude-test",
            "other",
        ] {
            assert!(of(m).is_empty(), "{m}");
        }
        assert_eq!(
            documented(
                ProviderKind::Bedrock,
                "us.anthropic.claude-opus-5-5-20260921-v1:0"
            ),
            [Low, Medium, High]
        );
        assert!(documented(ProviderKind::Bedrock, "amazon.nova-pro-v1:0").is_empty());
    }

    #[test]
    fn openai_levels_depend_on_the_model_and_on_tools() {
        let of = |m, tools| levels(ProviderKind::OpenAi, m, Value::Null, tools);
        assert_eq!(of("gpt-5", true), [Minimal, Low, Medium, High]);
        assert_eq!(of("gpt-5-2025-08-07", false), [Minimal, Low, Medium, High]);
        assert_eq!(of("gpt-5.5", false), [Low, Medium, High, Xhigh]);
        assert_eq!(of("gpt-6.3-astra", false), [Low, Medium, High, Xhigh]);
        assert_eq!(of("gpt-6-luna", false), [Low, Medium, High, Xhigh, Max]);
        // Chat Completions rejects a level together with tools.
        for m in ["gpt-5.4", "gpt-5.5", "gpt-6.3-astra", "gpt-6-luna"] {
            assert!(of(m, true).is_empty(), "{m}");
        }
        // Not on a page that was read: not guessed from the name.
        for m in ["gpt-5-mini", "gpt-5.9", "gpt-4o", "gpt-image-2.6-sunburst"] {
            assert!(of(m, false).is_empty(), "{m}");
        }
    }

    #[test]
    fn reported_lists_keep_only_known_names() {
        let d = json!({"effort": {"supported_levels": ["low", "high", "max", "ludicrous"],
            "default_level": "high"}});
        let s = support(ProviderKind::DeepSeek, "new-model", &d, true).unwrap();
        assert_eq!((s.levels, s.default), (vec![Low, High, Max], Some(High)));
        let x = json!({"capabilities": {"reasoning_effort": ["low", "high"],
            "default_reasoning_effort": "low"}});
        assert_eq!(levels(ProviderKind::Xai, "grok-4.7", x, true), [Low, High]);
        assert_eq!(
            documented(ProviderKind::Xai, "grok-4.7"),
            [Low, Medium, High, Xhigh]
        );
    }

    #[test]
    fn openrouter_null_means_all_and_absent_means_none() {
        let of = |d| levels(ProviderKind::OpenRouter, "x/y", d, true);
        assert_eq!(
            of(json!({"reasoning": {"supported_efforts": ["high", "low"]}})),
            [Low, High]
        );
        assert_eq!(
            of(json!({"reasoning": {"supported_efforts": null}})),
            Effort::ALL
        );
        assert!(of(json!({"reasoning": {"mandatory": true}})).is_empty());
        assert!(of(json!({"id": "x/y"})).is_empty());
    }

    #[test]
    fn ollama_on_off_models_have_no_levels() {
        let of = |v| levels(ProviderKind::Ollama, "m", json!({"thinking": v}), true);
        assert!(of(json!({"values": [true, false], "default": true})).is_empty());
        assert!(of(json!({"values": [false]})).is_empty());
        assert_eq!(
            of(json!({"values": ["low", "medium", "high"], "default": "medium"})),
            [Low, Medium, High]
        );
        assert!(documented(ProviderKind::Ollama, "gpt-oss:20b").is_empty());
    }

    #[test]
    fn gemini_table() {
        let of = |m| documented(ProviderKind::Gemini, m);
        assert_eq!(of("models/gemini-2.5-pro"), [Low, Medium, High]);
        assert_eq!(of("gemini-3-flash-preview"), [Minimal, Low, Medium, High]);
        assert_eq!(of("gemini-4-neon"), [Low, Medium, High, Xhigh]);
        for m in ["gemini-2.5-flash-image", "gemini-2.0-flash", "gemini-9"] {
            assert!(of(m).is_empty(), "{m}");
        }
    }

    #[test]
    fn providers_nobody_checked_offer_nothing() {
        for k in [
            ProviderKind::Custom,
            ProviderKind::LiteLlm,
            ProviderKind::Together,
            ProviderKind::Mistral,
            ProviderKind::AzureFoundry,
        ] {
            assert!(documented(k, "gpt-5").is_empty(), "{k:?}");
        }
    }
}
