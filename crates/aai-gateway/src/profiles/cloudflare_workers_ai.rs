//! Cloudflare Workers AI profile (tracker GW-4).
//!
//! Source for every fact here: `docs/integrations/providers/cloudflare-workers-ai.md`.

use std::time::Duration;

use chrono::{DateTime, Days, Utc};
use serde_json::Value;

use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::ProviderError;
use crate::error::truncate;

/// Prices are in Neurons, which "do not map directly to per-token prices in
/// the API" (doc: "Integration notes", "Pricing"); the model search response
/// fields are unconfirmed. Never store a price from the list.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// Cloudflare internal error codes from the doc's "Rate limits and usage
/// info" list and "Recommended FailureClass mapping". The native API wraps
/// errors in `{result, success, errors, messages}`; whether the OpenAI path
/// uses that envelope or `{"error": {...}}` is **unconfirmed**, so both are
/// read, plus the documented message text for 3036 and 5007. Auth failures
/// (bad token) have no documented code and stay with the generic rules.
pub fn classify(_status: u16, body: &str, retry_after: Option<Duration>) -> Option<ProviderError> {
    let msg = || truncate(body, 400);
    let lower = body.to_ascii_lowercase();
    let code = error_codes(body)
        .into_iter()
        .find(|c| KNOWN.contains(c))
        .or_else(|| {
            if lower.contains("daily free allocation") {
                Some(3036)
            } else if lower.contains("no such model") {
                Some(5007)
            } else {
                None
            }
        })?;
    Some(match code {
        // "You have used up your daily free allocation of 10,000 neurons."
        // Quota until 00:00 UTC. QuotaExhausted carries no retry time, so the
        // reset is stated in the message; see `free_allocation_resets_at`.
        3036 => ProviderError::QuotaExhausted(format!(
            "daily free Neuron allocation used up; resets at 00:00 UTC: {}",
            msg()
        )),
        // "Capacity temporarily exceeded, please try again."
        3040 => ProviderError::RateLimited { retry_after },
        5007 | 3042 | 5028 => ProviderError::ModelNotFound(msg()),
        // Needs Workers Paid plan, licence not accepted, private model.
        5035 | 5016 | 5018 | 3041 => ProviderError::Unsupported(msg()),
        3023 => ProviderError::Auth(msg()),
        3006 => ProviderError::ContextTooLong(msg()),
        3007 | 3008 => ProviderError::Timeout,
        3003 => ProviderError::InvalidRequest(msg()),
        _ => return None,
    })
}

const KNOWN: &[u64] = &[
    3036, 3040, 5007, 3042, 5028, 5035, 5016, 5018, 3041, 3023, 3006, 3007, 3008, 3003,
];

/// Codes from `errors[].code` (Cloudflare envelope) or `error.code`.
fn error_codes(body: &str) -> Vec<u64> {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let as_code = |c: &Value| c.as_u64().or_else(|| c.as_str()?.parse().ok());
    let mut codes: Vec<u64> = v["errors"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| as_code(&e["code"])).collect())
        .unwrap_or_default();
    codes.extend(as_code(&v["error"]["code"]));
    codes
}

/// When the daily free allocation comes back: "resetting daily at 00:00 UTC"
/// (doc: "Pricing and free tier").
pub fn free_allocation_resets_at(now: DateTime<Utc>) -> DateTime<Utc> {
    let tomorrow = now.date_naive() + Days::new(1);
    tomorrow.and_hms_opt(0, 0, 0).map_or(now, |t| t.and_utc())
}

/// How long until [`free_allocation_resets_at`], for an account cooldown.
pub fn until_free_allocation_reset(now: DateTime<Utc>) -> Duration {
    (free_allocation_resets_at(now) - now)
        .to_std()
        .unwrap_or_default()
}

/// The OpenAI-compatible path has no `/models`; the native
/// `/ai/models/search` per-model fields are **unconfirmed** (doc: "Model
/// discovery"), so no parser is guessed here.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<crate::types::ModelInfo>, ProviderError>> {
    None
}

/// JSON mode "does not support streaming" (doc: "OpenAI compatibility"), but
/// whether such a request is rejected or ignored is not documented, so the
/// body is left unchanged.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn envelope(code: u64, message: &str) -> String {
        serde_json::json!({
            "result": null, "success": false,
            "errors": [{"code": code, "message": message}], "messages": []
        })
        .to_string()
    }

    #[test]
    fn daily_allocation_is_quota() {
        let body = envelope(
            3036,
            "Account limited: You have used up your daily free allocation of 10,000 neurons.",
        );
        match classify(429, &body, None) {
            Some(ProviderError::QuotaExhausted(m)) => assert!(m.contains("00:00 UTC")),
            other => panic!("{other:?}"),
        }
        // Message text alone (OpenAI-path shape unconfirmed).
        let text = r#"{"error":{"message":"You have used up your daily free allocation of 10,000 neurons."}}"#;
        assert!(matches!(
            classify(429, text, None),
            Some(ProviderError::QuotaExhausted(_))
        ));
    }

    #[test]
    fn capacity_is_rate_limit() {
        let body = envelope(3040, "Capacity temporarily exceeded, please try again.");
        assert_eq!(
            classify(429, &body, None),
            Some(ProviderError::RateLimited { retry_after: None })
        );
    }

    #[test]
    fn model_codes() {
        for (status, code) in [(400, 5007), (404, 3042), (410, 5028)] {
            assert!(matches!(
                classify(status, &envelope(code, "No such model"), None),
                Some(ProviderError::ModelNotFound(_))
            ));
        }
        assert!(matches!(
            classify(403, &envelope(5035, "requires Workers Paid"), None),
            Some(ProviderError::Unsupported(_))
        ));
        assert!(matches!(
            classify(403, &envelope(3023, "Account blocked"), None),
            Some(ProviderError::Auth(_))
        ));
        assert!(matches!(
            classify(413, &envelope(3006, "Request too large"), None),
            Some(ProviderError::ContextTooLong(_))
        ));
        assert_eq!(
            classify(408, &envelope(3007, "timeout"), None),
            Some(ProviderError::Timeout)
        );
    }

    #[test]
    fn unknown_codes_fall_back() {
        assert_eq!(classify(429, &envelope(9999, "slow down"), None), None);
        assert_eq!(classify(401, "Unauthorized", None), None);
    }

    #[test]
    fn reset_is_next_utc_midnight() {
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 22, 30, 0).unwrap();
        let reset = free_allocation_resets_at(now);
        assert_eq!(reset, Utc.with_ymd_and_hms(2026, 12, 19, 0, 0, 0).unwrap());
        assert_eq!(
            until_free_allocation_reset(now),
            Duration::from_secs(90 * 60)
        );
    }
}
