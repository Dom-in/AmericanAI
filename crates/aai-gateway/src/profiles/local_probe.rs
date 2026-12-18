//! The real loopback HTTP client for [`super::local_detect`]. Rules cited
//! are from docs/integrations/providers/LOCAL_DETECTION.md.

use super::local_detect::{
    CONNECT_TIMEOUT, FetchError, FetchResponse, Fetched, LOOPBACK, MAX_BODY, ProbeHttp,
    REQUEST_TIMEOUT,
};
use async_trait::async_trait;

/// The real client (rules 1, 3, 4, 7, 8, 9).
#[derive(Clone)]
pub struct LoopbackClient {
    client: reqwest::Client,
}

impl LoopbackClient {
    pub fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| format!("probe client: {e}"))?;
        Ok(Self { client })
    }

    /// GET `http://127.0.0.1:<port><path>`, reading at most [`MAX_BODY`].
    pub async fn fetch(&self, port: u16, path: &str) -> Fetched {
        let url = format!("http://{LOOPBACK}:{port}{path}");
        let mut resp = self.client.get(url).send().await.map_err(fetch_error)?;
        if resp.content_length().is_some_and(|n| n > MAX_BODY as u64) {
            return Err(FetchError::TooLarge);
        }
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(fetch_error)? {
            if body.len() + chunk.len() > MAX_BODY {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(FetchResponse {
            status,
            content_type,
            body,
        })
    }
}

/// Connect-phase failures count as "nothing listening", even when they time
/// out: on Windows a refused loopback connection is retried by the OS and
/// surfaces as a connect timeout (seen in this crate's loopback test), while
/// a hung process that is listening still completes the TCP connect. Only a
/// timeout after connecting is "Not responding" (LOCAL_DETECTION.md
/// "Outcomes shown to the user").
fn fetch_error(e: reqwest::Error) -> FetchError {
    if e.is_connect() {
        FetchError::Refused
    } else if e.is_timeout() {
        FetchError::Timeout
    } else {
        FetchError::Other(e.to_string())
    }
}

#[async_trait]
impl ProbeHttp for LoopbackClient {
    async fn get(&self, port: u16, path: &str) -> Fetched {
        self.fetch(port, path).await
    }
}
