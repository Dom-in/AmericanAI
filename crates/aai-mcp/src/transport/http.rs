//! The Streamable HTTP transport.
//!
//! Every JSON-RPC message is its own POST. A response is either one JSON
//! document or an SSE stream scoped to the request (progress notifications,
//! then the response). Two shapes of the transport are in the field and both
//! are spoken here:
//!
//! * revision 2026-07-28: stateless; `MCP-Protocol-Version`, `Mcp-Method` and
//!   `Mcp-Name` headers on every POST; closing the response stream cancels
//!   the request; change notifications arrive on a long-lived
//!   `subscriptions/listen` response stream;
//! * revisions 2025-03-26 to 2025-11-25: optional `Mcp-Session-Id` assigned on
//!   `initialize` and echoed afterwards, a GET stream for server-initiated
//!   messages, cancellation by `notifications/cancelled`.
//!
//! Not implemented: resuming a broken stream with `Last-Event-ID` (a broken
//! stream fails the request) and the 2024-11-05 HTTP+SSE transport.
//! Redirects are never followed, so credentials cannot be forwarded to
//! another origin.

use crate::error::{McpError, McpResult};
use crate::oauth::challenge::Challenge;
use crate::protocol::headers::encode_header_value;
use crate::protocol::jsonrpc::{self, Incoming};
use crate::protocol::version::Era;
use crate::sanitize::sanitize_line;
use crate::transport::sse::SseParser;
use crate::transport::{
    Diagnostics, LogBuffer, ProtocolState, RequestOptions, Routed, ServerEvent, Transport,
    TransportLimits, inject_progress_token, route_notification,
};
use async_trait::async_trait;
use futures::StreamExt;
use parking_lot::{Mutex, RwLock};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

mod exchange;
mod request;

const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";
const ERROR_BODY_LIMIT: usize = 64 * 1024;

/// Where the access token of a signed-in server comes from. Asked for every
/// request, so a token can be renewed while the connection lives.
#[async_trait]
pub(crate) trait BearerSource: Send + Sync {
    /// `refused` is the token the server has just answered with 401.
    async fn token(&self, refused: Option<&str>) -> McpResult<String>;
    /// The server wants rights the token does not carry.
    async fn more_scopes_needed(&self, scopes: Vec<String>);
}

struct Inner {
    client: reqwest::Client,
    bearer: OnceLock<Arc<dyn BearerSource>>,
    url: reqwest::Url,
    /// Configured headers with secrets already substituted. Never logged.
    base_headers: HeaderMap,
    protocol: RwLock<ProtocolState>,
    session_id: RwLock<Option<String>>,
    next_id: AtomicU64,
    events: broadcast::Sender<ServerEvent>,
    closed: AtomicBool,
    shutdown: CancellationToken,
    log: Mutex<LogBuffer>,
    malformed: AtomicU64,
    oversized: AtomicU64,
    limits: TransportLimits,
}

pub struct HttpTransport {
    inner: Arc<Inner>,
}

impl HttpTransport {
    /// `headers` are the fully resolved request headers (including any
    /// `Authorization`); they are marked sensitive so they are not printed.
    pub fn new(
        url: &str,
        headers: Vec<(String, String)>,
        limits: TransportLimits,
        connect_timeout: Duration,
    ) -> McpResult<Self> {
        let url =
            reqwest::Url::parse(url).map_err(|e| McpError::Invalid(format!("server URL: {e}")))?;
        let mut base_headers = HeaderMap::new();
        for (name, value) in headers {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| McpError::Invalid(format!("invalid header name {name:?}")))?;
            let mut header_value = HeaderValue::from_str(&value).map_err(|_| {
                McpError::Invalid(format!(
                    "the value of header {name:?} contains characters not allowed in a header"
                ))
            })?;
            header_value.set_sensitive(true);
            base_headers.insert(header_name, header_value);
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .user_agent(concat!("AmericanAI-MCP/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| McpError::Transport(format!("HTTP client: {e}")))?;
        let (events, _) = broadcast::channel(64);
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                bearer: OnceLock::new(),
                url,
                base_headers,
                protocol: RwLock::new(ProtocolState::default()),
                session_id: RwLock::new(None),
                next_id: AtomicU64::new(1),
                events,
                closed: AtomicBool::new(false),
                shutdown: CancellationToken::new(),
                log: Mutex::new(LogBuffer::new(&limits)),
                malformed: AtomicU64::new(0),
                oversized: AtomicU64::new(0),
                limits,
            }),
        })
    }

    /// Authorise every request with a token from `source`.
    pub(crate) fn with_bearer_source(self, source: Arc<dyn BearerSource>) -> Self {
        self.inner.bearer.get_or_init(|| source);
        self
    }
}

fn transport_error(error: reqwest::Error) -> McpError {
    // `without_url`: the URL may carry a path the user considers private; the cause is enough.
    McpError::Transport(error.without_url().to_string())
}

fn header(name: &'static str, value: &str) -> Option<(HeaderName, HeaderValue)> {
    HeaderValue::from_str(value)
        .ok()
        .map(|v| (HeaderName::from_static(name), v))
}

/// What one message on a response stream means for the request being awaited.
enum Step {
    Done(McpResult<Value>),
    Continue,
}

#[async_trait]
impl Transport for HttpTransport {
    async fn request(
        &self,
        method: &str,
        mut params: Value,
        options: RequestOptions,
    ) -> McpResult<Value> {
        if self.is_closed() {
            return Err(McpError::ConnectionClosed("closed by the client".into()));
        }
        let inner = &self.inner;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        if options.progress.is_some() {
            inject_progress_token(&mut params, id);
        }
        let body = jsonrpc::request(id, method, params);
        // Dropping the exchange future closes the connection, which is how a
        // modern server learns the request was abandoned.
        tokio::select! {
            outcome = inner.exchange(id, method, &body, &options) => outcome,
            () = tokio::time::sleep(options.timeout) => {
                inner.cancel_remote(id, "timed out");
                Err(McpError::Timeout { method: method.to_string(), after: options.timeout })
            }
            () = options.cancel.cancelled() => {
                inner.cancel_remote(id, "cancelled by the client");
                Err(McpError::Cancelled)
            }
            () = inner.shutdown.cancelled() => Err(McpError::ConnectionClosed("closed by the client".into())),
        }
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        let response = self
            .inner
            .post(&jsonrpc::notification(method, params), &[])
            .await?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(self.inner.status_error(response).await)
        }
    }

    async fn listen(&self, params: Option<Value>) -> McpResult<()> {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let opened: McpResult<(Response, Option<u64>)> = match params {
                Some(params) => {
                    let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
                    let body = jsonrpc::request(id, "subscriptions/listen", params);
                    inner.post(&body, &[]).await.map(|r| (r, Some(id)))
                }
                None => {
                    let mut headers = inner.base_headers.clone();
                    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
                    if let Some((name, value)) = inner
                        .protocol
                        .read()
                        .version
                        .as_deref()
                        .and_then(|v| header(VERSION_HEADER, v))
                    {
                        headers.insert(name, value);
                    }
                    if let Some((name, value)) = inner
                        .session_id
                        .read()
                        .as_deref()
                        .and_then(|s| header(SESSION_HEADER, s))
                    {
                        headers.insert(name, value);
                    }
                    inner
                        .send(Method::GET, headers, None)
                        .await
                        .map(|r| (r, None))
                }
            };
            let reason = match opened {
                Ok((response, own_id)) => {
                    let is_stream = response
                        .headers()
                        .get(CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|c| c.to_ascii_lowercase().starts_with("text/event-stream"));
                    if response.status().is_success() && is_stream {
                        tokio::select! {
                            reason = inner.pump_events(response, own_id) => reason,
                            () = inner.shutdown.cancelled() => return,
                        }
                    } else {
                        format!(
                            "the server does not offer change notifications (HTTP {})",
                            response.status().as_u16()
                        )
                    }
                }
                Err(error) => format!("could not open the notification stream: {error}"),
            };
            // No subscribers is normal.
            let _ = inner.events.send(ServerEvent::SubscriptionEnded { reason });
        });
        Ok(())
    }

    fn events(&self) -> broadcast::Receiver<ServerEvent> {
        self.inner.events.subscribe()
    }

    fn set_protocol(&self, state: ProtocolState) {
        // No version yet means a handshake is about to start: any earlier session is over.
        if state.version.is_none() {
            *self.inner.session_id.write() = None;
        }
        *self.inner.protocol.write() = state;
    }

    fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Relaxed)
    }

    fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            pid: None,
            log_tail: self.inner.log.lock().tail(),
            malformed_messages: self.inner.malformed.load(Ordering::Relaxed),
            oversized_messages: self.inner.oversized.load(Ordering::Relaxed),
            closed: self.is_closed().then(|| "closed by the client".to_string()),
        }
    }

    /// End a legacy session with DELETE (servers may refuse; that is fine) and stop background streams.
    async fn close(&self) {
        if self.inner.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        self.inner.shutdown.cancel();
        let session = self.inner.session_id.write().take();
        if let Some(session) = session {
            let mut headers = self.inner.base_headers.clone();
            if let Some((name, value)) = header(SESSION_HEADER, &session) {
                headers.insert(name, value);
            }
            if let Some((name, value)) = self
                .inner
                .protocol
                .read()
                .version
                .as_deref()
                .and_then(|v| header(VERSION_HEADER, v))
            {
                headers.insert(name, value);
            }
            let request = self.inner.send(Method::DELETE, headers, None);
            match tokio::time::timeout(Duration::from_secs(3), request).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::debug!(%error, "terminating the MCP session failed")
                }
                Err(_) => tracing::debug!("terminating the MCP session timed out"),
            }
        }
        // No subscribers is normal.
        let _ = self.inner.events.send(ServerEvent::Closed {
            reason: "closed by the client".into(),
        });
    }
}
