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
//! stream fails the request), the 2024-11-05 HTTP+SSE transport, and OAuth.
//! Redirects are never followed, so credentials cannot be forwarded to
//! another origin.

use crate::error::{McpError, McpResult};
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
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Response, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";
const ERROR_BODY_LIMIT: usize = 64 * 1024;

struct Inner {
    client: reqwest::Client,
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

impl Inner {
    fn note(&self, text: &str) {
        self.log.lock().push(&format!("[client] {text}"));
    }

    fn era(&self) -> Option<Era> {
        self.protocol.read().era
    }

    /// Headers for a POST carrying `body`.
    fn post_headers(&self, body: &Value, extra: &[(String, String)]) -> HeaderMap {
        let mut headers = self.base_headers.clone();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let protocol = self.protocol.read().clone();
        if let Some((name, value)) = protocol
            .version
            .as_deref()
            .and_then(|v| header(VERSION_HEADER, v))
        {
            headers.insert(name, value);
        }
        if let Some((name, value)) = self
            .session_id
            .read()
            .as_deref()
            .and_then(|s| header(SESSION_HEADER, s))
        {
            headers.insert(name, value);
        }
        if protocol.era == Some(Era::Modern) {
            if let Some((name, value)) = body
                .get("method")
                .and_then(Value::as_str)
                .and_then(|m| header("mcp-method", m))
            {
                headers.insert(name, value);
            }
            let target = body
                .get("params")
                .and_then(|p| p.get("name").or_else(|| p.get("uri")))
                .and_then(Value::as_str);
            if let Some((name, value)) =
                target.and_then(|t| header("mcp-name", &encode_header_value(t)))
            {
                headers.insert(name, value);
            }
            for (name, value) in extra {
                if let (Ok(name), Ok(value)) = (
                    HeaderName::from_bytes(name.as_bytes()),
                    HeaderValue::from_str(value),
                ) {
                    headers.insert(name, value);
                }
            }
        }
        headers
    }

    async fn post(&self, body: &Value, extra: &[(String, String)]) -> McpResult<Response> {
        let text = body.to_string();
        if text.len() > self.limits.max_message_bytes {
            return Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            });
        }
        self.client
            .post(self.url.clone())
            .headers(self.post_headers(body, extra))
            .body(text)
            .send()
            .await
            .map_err(transport_error)
    }

    /// Read a whole body, refusing to buffer more than `limit` bytes.
    async fn read_body(&self, response: Response, limit: usize) -> McpResult<Vec<u8>> {
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(transport_error)?;
            if body.len() + chunk.len() > limit {
                self.oversized.fetch_add(1, Ordering::Relaxed);
                return Err(McpError::MessageTooLarge { limit });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// Turn a non-success status into an error, keeping a JSON-RPC error body if there is one.
    async fn status_error(&self, response: Response) -> McpError {
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return McpError::Auth {
                status: status.as_u16(),
            };
        }
        if status == StatusCode::NOT_FOUND && self.session_id.read().is_some() {
            return McpError::SessionExpired;
        }
        let body = match self.read_body(response, ERROR_BODY_LIMIT).await {
            Ok(body) => body,
            Err(_) => {
                return McpError::Http {
                    status: status.as_u16(),
                    detail: "response body unreadable or too large".into(),
                };
            }
        };
        if let Ok(Incoming::Response {
            outcome: Err(rpc), ..
        }) = serde_json::from_slice::<Value>(&body)
            .map_err(|e| e.to_string())
            .and_then(jsonrpc::classify)
        {
            return McpError::Rpc(rpc);
        }
        McpError::Http {
            status: status.as_u16(),
            detail: sanitize_line(&String::from_utf8_lossy(&body), 300),
        }
    }

    /// Handle one message received while waiting for the response to request `id`.
    fn step(self: &Arc<Self>, message: Value, id: u64, options: &RequestOptions) -> Step {
        match jsonrpc::classify(message) {
            Ok(Incoming::Response {
                id: Some(got),
                outcome,
            }) if got == id => Step::Done(outcome.map_err(McpError::Rpc)),
            // An error with no id on our own request's stream can only be about our request.
            Ok(Incoming::Response {
                id: None,
                outcome: Err(rpc),
            }) => Step::Done(Err(McpError::Rpc(rpc))),
            Ok(Incoming::Response { .. }) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note("ignored a response for a different request id");
                Step::Continue
            }
            Ok(Incoming::Notification { method, params }) => {
                match route_notification(&method, &params) {
                    Routed::Progress { token, progress } if token == id => {
                        if let Some(sink) = &options.progress {
                            // The caller may have stopped listening; progress is advisory.
                            let _ = sink.send(progress);
                        }
                    }
                    Routed::Event(event) => {
                        // No subscribers is normal.
                        let _ = self.events.send(event);
                    }
                    Routed::Log(line) => self.log.lock().push(&line),
                    Routed::Progress { .. }
                    | Routed::SubscriptionCancelled(_)
                    | Routed::Ignored => {}
                }
                Step::Continue
            }
            Ok(Incoming::Request {
                id: request_id,
                method,
                ..
            }) => {
                self.answer_server_request(request_id, &method);
                Step::Continue
            }
            Err(error) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note(&format!("ignored a malformed message: {error}"));
                Step::Continue
            }
        }
    }

    /// Legacy servers may send requests on a stream; answer pings, decline the rest.
    fn answer_server_request(self: &Arc<Self>, id: Value, method: &str) {
        if self.era() != Some(Era::Legacy) {
            self.malformed.fetch_add(1, Ordering::Relaxed);
            self.note(&format!(
                "ignored a server-initiated request ({})",
                sanitize_line(method, 80)
            ));
            return;
        }
        let reply = if method == "ping" {
            jsonrpc::result_response(&id, Value::Object(serde_json::Map::new()))
        } else {
            jsonrpc::error_response(&id, -32601, "Method not found")
        };
        let inner = self.clone();
        tokio::spawn(async move {
            match inner.post(&reply, &[]).await {
                Ok(response) if response.status().is_success() => {}
                Ok(response) => inner.note(&format!(
                    "the server rejected our reply to its request (HTTP {})",
                    response.status().as_u16()
                )),
                Err(error) => inner.note(&format!("could not answer a server request: {error}")),
            }
        });
    }

    /// Send a request and read its JSON or SSE response.
    async fn exchange(
        self: &Arc<Self>,
        id: u64,
        method: &str,
        body: &Value,
        options: &RequestOptions,
    ) -> McpResult<Value> {
        let response = self.post(body, &options.extra_headers).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(self.status_error(response).await);
        }
        if method == "initialize" {
            let session = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty() && s.len() <= 1024);
            *self.session_id.write() = session.map(str::to_string);
        }
        if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
            return Err(McpError::Protocol(format!(
                "the server acknowledged {method} without answering it"
            )));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if content_type.starts_with("text/event-stream") {
            let mut stream = response.bytes_stream();
            let mut parser = SseParser::new(self.limits.max_message_bytes);
            let mut events = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(transport_error)?;
                if let Err(error) = parser.feed(&chunk, &mut events) {
                    self.oversized.fetch_add(1, Ordering::Relaxed);
                    return Err(error);
                }
                for event in events.drain(..) {
                    if event.data.trim().is_empty() {
                        continue;
                    }
                    let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
                        self.malformed.fetch_add(1, Ordering::Relaxed);
                        self.note("ignored an SSE event that is not JSON");
                        continue;
                    };
                    if let Step::Done(outcome) = self.step(message, id, options) {
                        return outcome;
                    }
                }
            }
            Err(McpError::Transport(format!(
                "the response stream for {method} ended before the response arrived"
            )))
        } else if content_type.starts_with("application/json") {
            let body = self
                .read_body(response, self.limits.max_message_bytes)
                .await?;
            let parsed: Value = serde_json::from_slice(&body).map_err(|e| {
                McpError::Protocol(format!("the response to {method} is not JSON: {e}"))
            })?;
            // 2025-03-26 allowed a JSON array (batch) as the response body.
            let messages = match parsed {
                Value::Array(items) => items,
                single => vec![single],
            };
            for message in messages {
                if let Step::Done(outcome) = self.step(message, id, options) {
                    return outcome;
                }
            }
            Err(McpError::Protocol(format!(
                "the response body for {method} does not contain the response"
            )))
        } else {
            Err(McpError::Protocol(format!(
                "unexpected content type {:?} in the response to {method}",
                sanitize_line(&content_type, 80)
            )))
        }
    }

    /// Legacy cancellation is an explicit notification; modern cancellation is the closed stream itself.
    fn cancel_remote(self: &Arc<Self>, id: u64, reason: &'static str) {
        if self.era() != Some(Era::Legacy) {
            return;
        }
        let inner = self.clone();
        tokio::spawn(async move {
            let message = jsonrpc::notification(
                "notifications/cancelled",
                Some(serde_json::json!({"requestId": id, "reason": reason})),
            );
            if let Err(error) = inner.post(&message, &[]).await {
                tracing::debug!(%error, "could not send a cancellation notification");
            }
        });
    }

    /// Forward change notifications from a long-lived stream until it ends.
    async fn pump_events(self: &Arc<Self>, response: Response, own_id: Option<u64>) -> String {
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::new(self.limits.max_message_bytes);
        let mut events = Vec::new();
        let silent = RequestOptions::with_timeout(Duration::ZERO);
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                return "the notification stream broke".into();
            };
            if parser.feed(&chunk, &mut events).is_err() {
                self.oversized.fetch_add(1, Ordering::Relaxed);
                return "the server sent an oversized event".into();
            }
            for event in events.drain(..) {
                if event.data.trim().is_empty() {
                    continue;
                }
                let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
                    self.malformed.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                // A response to the listen request itself is the server's graceful close.
                if let Step::Done(outcome) = self.step(message, own_id.unwrap_or(u64::MAX), &silent)
                {
                    return match outcome {
                        Ok(_) => "the server ended the subscription".into(),
                        Err(error) => format!("the server refused the subscription: {error}"),
                    };
                }
            }
        }
        "the notification stream closed".into()
    }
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
                        .client
                        .get(inner.url.clone())
                        .headers(headers)
                        .send()
                        .await
                        .map(|r| (r, None))
                        .map_err(transport_error)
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
            let request = self
                .inner
                .client
                .delete(self.inner.url.clone())
                .headers(headers)
                .send();
            match tokio::time::timeout(Duration::from_secs(3), request).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::debug!(error = %error.without_url(), "terminating the MCP session failed")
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
