use crate::catalog::ProviderKind;
use crate::error::{ProviderError, classify};
use std::time::Duration;

/// Shared HTTP client. Connection pools are reused across all accounts.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .pool_idle_timeout(Duration::from_secs(90))
        .user_agent(concat!("AmericanAI/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static reqwest configuration is valid")
}

/// Send a request; map non-success statuses to errors classified by the
/// profile of `kind` (then the generic rules).
pub async fn send(
    kind: Option<ProviderKind>,
    rb: reqwest::RequestBuilder,
) -> Result<reqwest::Response, ProviderError> {
    let resp = rb.send().await?;
    let status = resp.status().as_u16();
    if status == 202 {
        // NVIDIA hosted "result pending" (GW-32): the polling URL is not
        // documented, so an accepted-but-unfinished request is unsupported.
        return Err(ProviderError::Unsupported(
            "the provider answered \"result pending\" (HTTP 202); polling for results is not supported".into(),
        ));
    }
    if resp.status().is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|s| Duration::from_secs_f64(s.max(0.0)));
    let body = match resp.text().await {
        Ok(b) => b,
        Err(e) => format!("(error body could not be read: {e})"),
    };
    Err(classify(kind, status, &body, retry_after))
}

pub async fn json(
    kind: Option<ProviderKind>,
    rb: reqwest::RequestBuilder,
) -> Result<serde_json::Value, ProviderError> {
    let resp = send(kind, rb).await?;
    resp.json()
        .await
        .map_err(|e| ProviderError::Decode(e.to_string()))
}
