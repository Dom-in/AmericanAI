//! Perplexity profile (Orchestrator API). Facts from
//! `docs/integrations/providers/perplexity.md`.
//!
//! - Errors: "Rate limits and usage info" error table and the "Error
//!   classification gaps" notes (GW-35). 402 can mean "credits exhausted"
//!   (account) or "requires usage tier" (model only); 403 means the model is
//!   not allowed (ZDR or org settings), not a bad key.
//! - Not handled: 400 for `perplexity/auto` "with no compatible model" should
//!   be ModelIncompatible, but its wording is not documented, so it stays
//!   with the generic rules.
//! - Models: Orchestrator `GET /orchestrator/v1/models` returns
//!   `pricing{input, output, cache_write, cache_read, unit}` with `unit`
//!   `usd_per_1m_tokens` ("Model discovery"). Parsed here so a price is only
//!   stored when that unit is stated.
//! - Requests: "Unsupported field values return HTTP 400 with the exact
//!   problem in `error.message`", per model; no field list is documented, so
//!   nothing is stripped.

use std::time::Duration;

use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;
use crate::types::{InfoSource, ModelInfo, Pricing, Support};

/// "Model discovery": `unit` is `usd_per_1m_tokens`.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::PerMillionTokens,
    currency: PriceCurrency::Usd,
};

const PRICE_UNIT: &str = "usd_per_1m_tokens";

pub fn classify(status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    match status {
        // "The model '...' requires usage tier 2 or higher": only this model
        // is out of reach; the account is healthy.
        402 if body.to_ascii_lowercase().contains("requires usage tier") => {
            Some(ProviderError::Unsupported(truncate(body, 400)))
        }
        // "model not allowed: ZDR restriction, org access settings, or org
        // access restriction".
        403 => Some(ProviderError::Unsupported(truncate(body, 400))),
        // Request/token limits and upstream overload, all with `Retry-After`.
        429 => Some(ProviderError::RateLimited { retry_after }),
        // 401 and 402 credits exhausted: generic rules match.
        _ => None,
    }
}

pub fn parse_models(json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    let items = json["data"].as_array()?;
    let models = items
        .iter()
        .filter_map(|m| {
            let mut info = ModelInfo::basic(m["id"].as_str()?);
            info.capabilities.streaming = Support::Yes;
            let p = &m["pricing"];
            let price = |k: &str| p[k].as_f64().and_then(|x| PRICE.usd_per_million(x));
            if p["unit"].as_str() == Some(PRICE_UNIT)
                && let (Some(i), Some(o)) = (price("input"), price("output"))
            {
                info.pricing = Some(Pricing {
                    input_per_mtok: i,
                    output_per_mtok: o,
                    source: InfoSource::Provider,
                });
            }
            // No context window, modality or tool fields are returned.
            info.details = m.clone();
            Some(info)
        })
        .collect();
    Some(Ok(models))
}

/// No rejected fields are documented (see module notes).
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;
    use serde_json::json;

    fn err(kind: &str, message: &str) -> String {
        json!({"error": {"type": kind, "message": message}}).to_string()
    }

    #[test]
    fn tier_gate_is_model_incompatible_but_credits_are_account() {
        let tier = err(
            "invalid_request_error",
            "The model 'anthropic/claude-opus' requires usage tier 2 or higher",
        );
        assert_eq!(
            classify(402, &tier, None).unwrap().class(),
            FailureClass::ModelIncompatible
        );
        let credits = err("billing_error", "Your account has run out of credits");
        assert_eq!(classify(402, &credits, None), None);
        assert_eq!(
            ProviderError::from_http(402, &credits, None).class(),
            FailureClass::AccountUnavailable
        );
    }

    #[test]
    fn model_access_403_is_model_incompatible() {
        let e = classify(403, &err("permission_error", "model not allowed"), None).unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        assert_eq!(
            classify(401, &err("authentication_error", "invalid key"), None),
            None
        );
    }

    #[test]
    fn rate_limits_keep_retry_after() {
        let ra = Some(Duration::from_secs(5));
        for m in [
            "Request rate limit exceeded, please try again later.",
            "Token rate limit exceeded, please try again later.",
        ] {
            let e = classify(429, &err("rate_limit_error", m), ra);
            assert_eq!(e, Some(ProviderError::RateLimited { retry_after: ra }));
        }
    }

    #[test]
    fn parses_orchestrator_prices_only_with_stated_unit() {
        // Field names from the doc's "Model discovery" section.
        let v = json!({"object": "list", "data": [
            {"id": "perplexity/kimi-k3", "object": "model", "created": 1, "owned_by": "perplexity",
             "pricing": {"input": 0.6, "output": 2.5, "cache_write": 0.0, "cache_read": 0.15,
                         "unit": "usd_per_1m_tokens"}},
            {"id": "x/other", "object": "model", "pricing": {"input": 1.0, "output": 2.0}}
        ]});
        let models = parse_models(&v).unwrap().unwrap();
        let p = models[0].pricing.as_ref().unwrap();
        assert_eq!((p.input_per_mtok, p.output_per_mtok), (0.6, 2.5));
        assert!(models[1].pricing.is_none());
        assert_eq!(models[0].context_window, None);
    }
}
