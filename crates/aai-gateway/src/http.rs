use crate::error::ProviderError;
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

/// Send a request; map non-success statuses to classified errors.
pub async fn send(rb: reqwest::RequestBuilder) -> Result<reqwest::Response, ProviderError> {
    let resp = rb.send().await?;
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|s| Duration::from_secs_f64(s.max(0.0)));
    let body = resp.text().await.unwrap_or_default();
    Err(ProviderError::from_http(status, &body, retry_after))
}

pub async fn json(rb: reqwest::RequestBuilder) -> Result<serde_json::Value, ProviderError> {
    let resp = send(rb).await?;
    resp.json()
        .await
        .map_err(|e| ProviderError::Decode(e.to_string()))
}
