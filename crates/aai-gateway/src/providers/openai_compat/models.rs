//! Generic OpenAI-style model-list parser, used when a provider's profile has
//! no parser of its own. Prices go through a [`PriceSpec`] (GW-1, GW-7, GW-41).

use crate::profiles::{PriceCurrency, PriceSpec, PriceUnit};
use crate::types::*;
use serde_json::{Value, json};

/// Parse `{"data": [...]}`, a bare array, or `{"models": [...]}`.
/// `spec` is the provider's price unit; `None` keeps the field-name rules
/// (`prompt`/`completion` USD per token, `input`/`output` USD per million).
pub(crate) fn parse_models(v: &Value, local: bool, spec: Option<PriceSpec>) -> Vec<ModelInfo> {
    let empty = Vec::new();
    let items = v["data"]
        .as_array()
        .or_else(|| v.as_array())
        .or_else(|| v["models"].as_array())
        .unwrap_or(&empty);
    items
        .iter()
        .filter_map(|m| parse_model(m, local, spec))
        .collect()
}

fn parse_model(m: &Value, local: bool, spec: Option<PriceSpec>) -> Option<ModelInfo> {
    let id = m["id"].as_str().or(m["name"].as_str())?.to_string();
    let mut info = ModelInfo::basic(&id);
    if let Some(n) = m["name"].as_str().or(m["display_name"].as_str()) {
        info.display_name = n.to_string();
    }
    // Context window: OpenRouter/Together `context_length`, Groq `context_window`, others `max_model_len` (vLLM).
    info.context_window = ["context_length", "context_window", "max_model_len"]
        .iter()
        .find_map(|k| m[*k].as_u64())
        .or_else(|| m["top_provider"]["context_length"].as_u64())
        .map(|n| n as u32);
    info.max_output_tokens = m["top_provider"]["max_completion_tokens"]
        .as_u64()
        .map(|n| n as u32);

    info.details = m.clone();
    if local {
        info.pricing = Some(Pricing {
            input_per_mtok: 0.0,
            output_per_mtok: 0.0,
            source: InfoSource::Local,
        });
    } else {
        price(m, spec, &mut info);
    }

    // Capabilities, where reported (OpenRouter).
    if let Some(params) = m["supported_parameters"].as_array() {
        let has = |s: &str| params.iter().any(|p| p.as_str() == Some(s));
        info.capabilities.tools = Support::from_bool(has("tools"));
        info.capabilities.structured_output =
            Support::from_bool(has("structured_outputs") || has("response_format"));
        info.capabilities.reasoning =
            Support::from_bool(has("reasoning") || has("include_reasoning"));
    }
    if let Some(mods) = m["architecture"]["input_modalities"].as_array() {
        info.capabilities.vision =
            Support::from_bool(mods.iter().any(|x| x.as_str() == Some("image")));
        info.capabilities.audio_input =
            Support::from_bool(mods.iter().any(|x| x.as_str() == Some("audio")));
    }
    info.capabilities.streaming = Support::Yes; // part of the protocol
    if id.contains("embed") {
        info.capabilities.embeddings = Support::Yes;
    }
    Some(info)
}

/// Read `pricing.prompt/completion` or `pricing.input/output`. A price is
/// stored only in USD with a known unit; a known non-USD price is kept in
/// `details.listed_price` with its currency, never converted.
fn price(m: &Value, spec: Option<PriceSpec>, info: &mut ModelInfo) {
    let p = &m["pricing"];
    let (listed, field_unit) =
        if let (Some(i), Some(o)) = (num(&p["prompt"]), num(&p["completion"])) {
            ((i, o), PriceUnit::PerToken)
        } else if let (Some(i), Some(o)) = (num(&p["input"]), num(&p["output"])) {
            ((i, o), PriceUnit::PerMillionTokens)
        } else {
            return;
        };
    let spec = spec.unwrap_or(PriceSpec {
        unit: field_unit,
        currency: PriceCurrency::Usd,
    });
    if let (Some(i), Some(o)) = (
        spec.usd_per_million(listed.0),
        spec.usd_per_million(listed.1),
    ) {
        info.pricing = Some(Pricing {
            input_per_mtok: i,
            output_per_mtok: o,
            source: InfoSource::Provider,
        });
    } else if spec.unit != PriceUnit::Unknown
        && let Some(d) = info.details.as_object_mut()
    {
        d.insert(
            "listed_price".into(),
            json!({
                "currency": format!("{:?}", spec.currency).to_uppercase(),
                "unit": format!("{:?}", spec.unit),
                "input": listed.0,
                "output": listed.1,
            }),
        );
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n: &f64| *n >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(unit: PriceUnit, currency: PriceCurrency) -> Option<PriceSpec> {
        Some(PriceSpec { unit, currency })
    }

    #[test]
    fn parses_openrouter_model_metadata() {
        let v = json!({"data": [{
            "id": "meta-llama/llama-3.3-70b-instruct", "name": "Llama 3.3 70B",
            "context_length": 131072,
            "pricing": {"prompt": "0.0000001", "completion": "0.0000003"},
            "architecture": {"input_modalities": ["text"]},
            "supported_parameters": ["tools", "temperature"]
        }]});
        let m = &parse_models(&v, false, None)[0];
        assert_eq!(m.context_window, Some(131072));
        assert!((m.pricing.as_ref().unwrap().input_per_mtok - 0.1).abs() < 1e-9);
        assert_eq!(m.capabilities.tools, Support::Yes);
        assert_eq!(m.capabilities.vision, Support::No);
    }

    #[test]
    fn plain_model_lists_leave_capabilities_unknown() {
        let v = json!({"data": [{"id": "gpt-x", "object": "model"}]});
        let m = &parse_models(&v, false, None)[0];
        assert_eq!(m.capabilities.tools, Support::Unknown);
        assert!(m.pricing.is_none(), "pricing must never be invented");
    }

    /// GW-1: a per-token `input/output` price is not read as per million.
    #[test]
    fn the_profile_price_unit_wins_over_field_names() {
        let v =
            json!({"data": [{"id": "x", "pricing": {"input": "0.000002", "output": "0.000004"}}]});
        let m = &parse_models(&v, false, spec(PriceUnit::PerToken, PriceCurrency::Usd))[0];
        let p = m.pricing.as_ref().unwrap();
        assert!((p.input_per_mtok - 2.0).abs() < 1e-9);
        assert!((p.output_per_mtok - 4.0).abs() < 1e-9);
    }

    /// GW-41: an unknown unit stores no price at all.
    #[test]
    fn unknown_unit_stores_no_price() {
        let v = json!({"data": [{"id": "x", "pricing": {"input": 1500, "output": 3000}}]});
        let m = &parse_models(&v, false, spec(PriceUnit::Unknown, PriceCurrency::Usd))[0];
        assert!(m.pricing.is_none());
        assert!(m.details.get("listed_price").is_none());
    }

    /// GW-7: CNY is never put in the USD fields; the original is recorded.
    #[test]
    fn non_usd_prices_are_kept_out_of_usd_fields() {
        let v =
            json!({"data": [{"id": "ernie", "pricing": {"input": "0.004", "output": "0.016"}}]});
        let m = &parse_models(
            &v,
            false,
            spec(PriceUnit::PerThousandTokens, PriceCurrency::Cny),
        )[0];
        assert!(m.pricing.is_none());
        let lp = &m.details["listed_price"];
        assert_eq!(lp["currency"], "CNY");
        assert_eq!(lp["unit"], "PerThousandTokens");
        assert_eq!(lp["input"], 0.004);
    }

    #[test]
    fn reads_models_arrays_with_names() {
        let v = json!({"models": [{"name": "command-a"}]});
        assert_eq!(parse_models(&v, false, None)[0].model_id, "command-a");
    }
}
