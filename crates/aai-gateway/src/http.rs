use crate::catalog::ProviderKind;
use crate::error::{FailureClass, ProviderError, classify};
use std::time::Duration;

mod retry_hint;

/// Shared HTTP client. Connection pools are reused across all accounts.
pub fn client() -> reqwest::Client {
    build(reqwest::redirect::Policy::default())
}

/// A client that never follows a redirect, for requests that carry a sign-in
/// token: an answer cannot send the token on to another address.
pub fn direct_client() -> reqwest::Client {
    build(reqwest::redirect::Policy::none())
}

fn build(redirects: reqwest::redirect::Policy) -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(redirects)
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
    let retry_after = retry_hint::retry_after(resp.headers());
    let do_not_retry = retry_hint::says_do_not_retry(resp.headers());
    let body = match resp.text().await {
        Ok(b) => b,
        Err(e) => format!("(error body could not be read: {e})"),
    };
    Err(no_retry_if_told(
        classify(kind, status, &body, retry_after),
        do_not_retry,
    ))
}

/// Anthropic's `x-should-retry: false`: a failure that would otherwise be
/// retried (Transient) is reported as one that must not be. Other classes
/// already stop retries, so they are kept as they are.
fn no_retry_if_told(err: ProviderError, do_not_retry: bool) -> ProviderError {
    if do_not_retry && err.class() == FailureClass::Transient {
        ProviderError::InvalidRequest(format!(
            "the provider said not to retry this request (x-should-retry: false): {err}"
        ))
    } else {
        err
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_retry_false_stops_transient_failures_only() {
        let server = ProviderError::Server {
            status: 500,
            message: "api_error".into(),
        };
        let out = no_retry_if_told(server.clone(), true);
        assert_eq!(out.class(), FailureClass::Fatal);
        assert!(out.to_string().contains("x-should-retry: false"), "{out}");
        assert_eq!(no_retry_if_told(server.clone(), false), server);
        let auth = ProviderError::Auth("bad key".into());
        assert_eq!(no_retry_if_told(auth.clone(), true), auth);
    }
}
