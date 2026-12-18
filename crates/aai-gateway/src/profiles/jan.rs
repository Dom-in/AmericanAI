//! Jan profile. Facts: docs/integrations/providers/jan.md.

use super::local_common::{context_size, out_of_memory};
use super::{PriceCurrency, PriceSpec, PriceUnit};
use crate::error::ProviderError;
use crate::types::ModelInfo;
use serde_json::Value;
use std::time::Duration;

/// No prices listed (jan.md "Pricing"). Whether a remote-provider model can
/// be reached through the local API is not documented, so the list itself
/// is not priced here; the adapter's `local` flag decides.
pub const PRICE: PriceSpec = PriceSpec {
    unit: PriceUnit::Unknown,
    currency: PriceCurrency::Usd,
};

/// jan.md integration table: llama.cpp context text (GW-17) and the log
/// strings for memory (GW-16 heuristic). HTTP statuses are not documented.
pub fn classify(status: u16, body: &str, _retry_after: Option<Duration>) -> Option<ProviderError> {
    context_size(status, body).or_else(|| out_of_memory(status, body))
}

/// `/v1/models` returns ids only (jan.md "Model discovery"): generic parser.
pub fn parse_models(_json: &Value) -> Option<Result<Vec<ModelInfo>, ProviderError>> {
    None
}

/// Request parameters are not documented (jan.md "OpenAI compatibility"):
/// nothing is removed on a guess.
pub fn adjust_request(_model: &str, _body: &mut Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FailureClass;

    #[test]
    fn classifies_documented_log_texts() {
        let e = classify(500, "ggml: failed to allocate CUDA0 buffer", None).unwrap();
        assert_eq!(e.class(), FailureClass::ModelIncompatible);
        let e = classify(400, "exceeds the available context size (4096)", None).unwrap();
        assert!(matches!(e, ProviderError::ContextTooLong(_)));
        assert!(classify(401, "", None).is_none());
    }
}
