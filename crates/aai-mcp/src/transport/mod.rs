//! Transports: how JSON-RPC messages reach a server.
//!
//! Two are implemented: [`stdio::StdioTransport`] (a child process) and
//! [`http::HttpTransport`] (Streamable HTTP). Both treat the peer as hostile:
//! message sizes are capped, malformed input is counted and skipped, and no
//! request can wait forever.

pub mod env;
pub mod http;
pub mod process;
pub mod sse;
pub mod stdio;

use crate::error::McpResult;
use crate::protocol::types::Progress;
use crate::protocol::version::{Era, meta};
use crate::sanitize::sanitize_line;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

/// Size limits of a connection.
#[derive(Debug, Clone, Copy)]
pub struct TransportLimits {
    /// Largest single JSON-RPC message accepted from, or sent to, a server.
    pub max_message_bytes: usize,
    /// Lines of server stderr (and client diagnostics) kept for display.
    pub log_lines: usize,
    /// Longest kept log line, in characters.
    pub log_line_chars: usize,
}

impl Default for TransportLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: 8 * 1024 * 1024,
            log_lines: 200,
            log_line_chars: 2000,
        }
    }
}

/// Per-request controls.
#[derive(Debug, Clone)]
pub struct RequestOptions {
    /// Hard limit; progress notifications do not extend it.
    pub timeout: Duration,
    pub cancel: CancellationToken,
    /// When set, the request opts into progress notifications, delivered here.
    pub progress: Option<mpsc::UnboundedSender<Progress>>,
    /// Extra HTTP headers for this request (`Mcp-Param-*`); ignored on stdio.
    pub extra_headers: Vec<(String, String)>,
}

impl RequestOptions {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            cancel: CancellationToken::new(),
            progress: None,
            extra_headers: Vec::new(),
        }
    }
}

/// Something a server reported outside of a request/response exchange.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    ToolsListChanged,
    ResourcesListChanged,
    PromptsListChanged,
    ResourceUpdated {
        uri: String,
    },
    /// The server confirmed a `subscriptions/listen` stream.
    SubscriptionAcknowledged,
    /// A change-notification stream ended; changes are no longer pushed.
    SubscriptionEnded {
        reason: String,
    },
    /// The connection is gone (process exit, pipe closed).
    Closed {
        reason: String,
    },
}

/// What the client negotiated, as far as a transport needs to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProtocolState {
    pub era: Option<Era>,
    /// Sent as `MCP-Protocol-Version` on HTTP when set.
    pub version: Option<String>,
}

/// Health information for display. All text in it is sanitised.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub pid: Option<u32>,
    /// Most recent stderr lines of a stdio server, plus client-side notes.
    pub log_tail: Vec<String>,
    pub malformed_messages: u64,
    pub oversized_messages: u64,
    pub closed: Option<String>,
}

#[async_trait]
pub trait Transport: Send + Sync + 'static {
    /// Send a request and wait for its result. Returns the JSON-RPC `result`,
    /// or an error for a JSON-RPC error, timeout, cancellation or broken transport.
    async fn request(
        &self,
        method: &str,
        params: Value,
        options: RequestOptions,
    ) -> McpResult<Value>;

    async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()>;

    /// Start receiving change notifications. With `Some(params)` a modern
    /// `subscriptions/listen` stream is opened; with `None` the legacy
    /// mechanism of the transport is used (nothing to do on stdio, the GET
    /// stream on HTTP). Failure to subscribe is reported as an event, since
    /// subscriptions are optional.
    async fn listen(&self, params: Option<Value>) -> McpResult<()>;

    fn events(&self) -> broadcast::Receiver<ServerEvent>;

    /// Tell the transport which lifecycle and revision are in use.
    fn set_protocol(&self, state: ProtocolState);

    fn is_closed(&self) -> bool;

    fn diagnostics(&self) -> Diagnostics;

    /// Shut the connection down cleanly. Idempotent.
    async fn close(&self);
}

/// Bounded, sanitised line log (server stderr and client notes about the server).
#[derive(Debug)]
pub(crate) struct LogBuffer {
    lines: VecDeque<String>,
    max_lines: usize,
    max_chars: usize,
}

impl LogBuffer {
    pub fn new(limits: &TransportLimits) -> Self {
        Self {
            lines: VecDeque::new(),
            max_lines: limits.log_lines.max(1),
            max_chars: limits.log_line_chars.max(16),
        }
    }

    pub fn push(&mut self, line: &str) {
        let clean = sanitize_line(line, self.max_chars);
        if clean.is_empty() {
            return;
        }
        if self.lines.len() == self.max_lines {
            self.lines.pop_front();
        }
        self.lines.push_back(clean);
    }

    pub fn tail(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }
}

/// What to do with a notification from a server.
#[derive(Debug, PartialEq)]
pub(crate) enum Routed {
    Progress {
        token: u64,
        progress: Progress,
    },
    Event(ServerEvent),
    /// The server tore down the subscription opened by this request id.
    SubscriptionCancelled(u64),
    /// A server log line (deprecated `notifications/message`): text for the log buffer.
    Log(String),
    Ignored,
}

pub(crate) fn route_notification(method: &str, params: &Value) -> Routed {
    match method {
        "notifications/progress" => {
            let token = params.get("progressToken").and_then(Value::as_u64);
            let progress = params.get("progress").and_then(Value::as_f64);
            match (token, progress) {
                (Some(token), Some(progress)) => Routed::Progress {
                    token,
                    progress: Progress {
                        progress,
                        total: params.get("total").and_then(Value::as_f64),
                        message: params
                            .get("message")
                            .and_then(Value::as_str)
                            .map(|m| sanitize_line(m, 500)),
                    },
                },
                _ => Routed::Ignored,
            }
        }
        "notifications/tools/list_changed" => Routed::Event(ServerEvent::ToolsListChanged),
        "notifications/resources/list_changed" => Routed::Event(ServerEvent::ResourcesListChanged),
        "notifications/prompts/list_changed" => Routed::Event(ServerEvent::PromptsListChanged),
        "notifications/resources/updated" => match params.get("uri").and_then(Value::as_str) {
            Some(uri) => Routed::Event(ServerEvent::ResourceUpdated {
                uri: sanitize_line(uri, 2000),
            }),
            None => Routed::Ignored,
        },
        "notifications/subscriptions/acknowledged" => {
            Routed::Event(ServerEvent::SubscriptionAcknowledged)
        }
        "notifications/cancelled" => match params.get("requestId").and_then(Value::as_u64) {
            Some(id) => Routed::SubscriptionCancelled(id),
            None => Routed::Ignored,
        },
        "notifications/message" => {
            let level = params
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("info");
            let data = params
                .get("data")
                .map(|d| d.as_str().map_or_else(|| d.to_string(), str::to_string))
                .unwrap_or_default();
            Routed::Log(format!("[server log {level}] {data}"))
        }
        _ => Routed::Ignored,
    }
}

/// Add `progressToken` to a request's `_meta`, creating `_meta` if needed.
pub(crate) fn inject_progress_token(params: &mut Value, token: u64) {
    if let Value::Object(map) = params {
        let entry = map
            .entry("_meta")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Value::Object(meta_map) = entry {
            meta_map.insert(meta::PROGRESS_TOKEN.to_string(), Value::from(token));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn log_buffer_is_bounded_and_sanitised() {
        let limits = TransportLimits {
            log_lines: 3,
            log_line_chars: 20,
            ..TransportLimits::default()
        };
        let mut log = LogBuffer::new(&limits);
        for i in 0..10 {
            log.push(&format!("line {i}\u{001B}[0m"));
        }
        log.push(&"x".repeat(500));
        let tail = log.tail();
        assert_eq!(tail.len(), 3);
        assert_eq!(tail[0], "line 8[0m");
        assert!(tail[2].chars().count() < 40);
    }

    #[test]
    fn notifications_are_routed() {
        assert_eq!(
            route_notification(
                "notifications/progress",
                &json!({"progressToken": 7, "progress": 0.5, "total": 1})
            ),
            Routed::Progress {
                token: 7,
                progress: Progress {
                    progress: 0.5,
                    total: Some(1.0),
                    message: None
                }
            }
        );
        assert_eq!(
            route_notification("notifications/progress", &json!({"progressToken": "x"})),
            Routed::Ignored
        );
        assert_eq!(
            route_notification("notifications/tools/list_changed", &Value::Null),
            Routed::Event(ServerEvent::ToolsListChanged)
        );
        assert_eq!(
            route_notification("notifications/cancelled", &json!({"requestId": 4})),
            Routed::SubscriptionCancelled(4)
        );
        assert_eq!(
            route_notification("notifications/whatever", &json!({})),
            Routed::Ignored
        );
    }

    #[test]
    fn progress_token_is_added_to_meta() {
        let mut params = json!({"name": "t", "_meta": {"k": 1}});
        inject_progress_token(&mut params, 9);
        assert_eq!(params["_meta"], json!({"k": 1, "progressToken": 9}));
        let mut params = json!({"name": "t"});
        inject_progress_token(&mut params, 3);
        assert_eq!(params["_meta"]["progressToken"], 3);
    }
}
