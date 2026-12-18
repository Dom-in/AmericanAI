//! The stdio transport: a server is a child process speaking newline-delimited
//! JSON-RPC on its standard streams.
//!
//! One reader task owns the server's stdout and routes every line: responses
//! to the request that is waiting for them, notifications to progress sinks or
//! the event channel, everything unparseable to a counter and the log. A
//! second task drains stderr into the bounded log. Requests wait on a oneshot
//! under a timeout, so nothing the server does (or fails to do) can block a
//! caller forever.

use crate::error::{McpError, McpResult};
use crate::protocol::jsonrpc::{self, Incoming};
use crate::protocol::types::Progress;
use crate::protocol::version::Era;
use crate::transport::process::{ProcessSpec, SpawnedProcess, TreeGuard, spawn};
use crate::transport::{
    Diagnostics, LogBuffer, ProtocolState, RequestOptions, Routed, ServerEvent, Transport,
    TransportLimits, inject_progress_token, route_notification,
};
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{broadcast, mpsc, oneshot};

/// How long to wait for the rest of stderr once stdout has closed.
const STDERR_DRAIN: Duration = Duration::from_millis(300);

/// How long a server gets to exit after its stdin is closed before the job is terminated.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// Bytes kept from each end of a line that exceeded the size limit.
const FRAGMENT: usize = 512;

struct Pending {
    reply: oneshot::Sender<McpResult<Value>>,
    progress: Option<mpsc::UnboundedSender<Progress>>,
}

/// State shared between callers and the reader task.
struct Shared {
    writer: tokio::sync::Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<u64, Pending>>,
    /// Ids of open `subscriptions/listen` requests.
    subscriptions: Mutex<HashSet<u64>>,
    next_id: AtomicU64,
    events: broadcast::Sender<ServerEvent>,
    closed: Mutex<Option<String>>,
    /// Becomes true when stderr has been read to its end.
    stderr_done: tokio::sync::watch::Sender<bool>,
    /// Legacy servers may send requests (ping) that must be answered.
    legacy: AtomicBool,
    log: Mutex<LogBuffer>,
    malformed: AtomicU64,
    oversized: AtomicU64,
    limits: TransportLimits,
}

struct ProcessHandle {
    child: Child,
    guard: TreeGuard,
}

pub struct StdioTransport {
    shared: Arc<Shared>,
    process: tokio::sync::Mutex<Option<ProcessHandle>>,
    pid: u32,
}

impl StdioTransport {
    /// Start the server process and begin reading from it.
    pub fn start(spec: &ProcessSpec, limits: TransportLimits) -> McpResult<Self> {
        let SpawnedProcess {
            child,
            guard,
            pid,
            stdin,
            stdout,
            stderr,
        } = spawn(spec)?;
        let (events, _) = broadcast::channel(64);
        let shared = Arc::new(Shared {
            writer: tokio::sync::Mutex::new(Some(stdin)),
            pending: Mutex::new(HashMap::new()),
            subscriptions: Mutex::new(HashSet::new()),
            next_id: AtomicU64::new(1),
            events,
            closed: Mutex::new(None),
            stderr_done: tokio::sync::watch::Sender::new(false),
            legacy: AtomicBool::new(false),
            log: Mutex::new(LogBuffer::new(&limits)),
            malformed: AtomicU64::new(0),
            oversized: AtomicU64::new(0),
            limits,
        });
        tokio::spawn(stderr_loop(shared.clone(), stderr));
        tokio::spawn(read_loop(shared.clone(), stdout));
        Ok(Self {
            shared,
            process: tokio::sync::Mutex::new(Some(ProcessHandle { child, guard })),
            pid,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
}

/// One line read from the server.
#[derive(Debug, PartialEq)]
enum Frame {
    Line(Vec<u8>),
    /// The line exceeded the limit; only its two ends were kept.
    Oversized {
        head: Vec<u8>,
        tail: Vec<u8>,
        total: usize,
    },
}

/// Read one newline-terminated frame without ever buffering more than
/// `max` bytes (plus one read buffer) of it. `Ok(None)` is end of stream.
async fn read_frame<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> std::io::Result<Option<Frame>> {
    let mut line: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut oversized: Option<(Vec<u8>, Vec<u8>)> = None;
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            if total == 0 {
                return Ok(None);
            }
            break;
        }
        let newline = buffer.iter().position(|b| *b == b'\n');
        let chunk = &buffer[..newline.unwrap_or(buffer.len())];
        total += chunk.len();
        match &mut oversized {
            Some((_, tail)) => {
                tail.extend_from_slice(chunk);
                if tail.len() > FRAGMENT {
                    tail.drain(..tail.len() - FRAGMENT);
                }
            }
            None => {
                line.extend_from_slice(chunk);
                if line.len() > max {
                    let head = line[..FRAGMENT.min(line.len())].to_vec();
                    let tail = line[line.len().saturating_sub(FRAGMENT)..].to_vec();
                    line = Vec::new();
                    oversized = Some((head, tail));
                }
            }
        }
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            break;
        }
    }
    Ok(Some(match oversized {
        Some((head, tail)) => Frame::Oversized { head, tail, total },
        None => Frame::Line(line),
    }))
}

async fn read_loop<R: AsyncRead + Unpin>(shared: Arc<Shared>, stdout: R) {
    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let reason = loop {
        match read_frame(&mut reader, shared.limits.max_message_bytes).await {
            Ok(Some(Frame::Line(bytes))) => shared.handle_line(&bytes).await,
            Ok(Some(Frame::Oversized { head, tail, total })) => {
                shared.handle_oversized(&head, &tail, total)
            }
            Ok(None) => break "the server process closed its output".to_string(),
            Err(error) => break format!("reading from the server failed: {error}"),
        }
    };
    shared.drain_stderr().await;
    shared.mark_closed(&reason);
}

async fn stderr_loop<R: AsyncRead + Unpin>(shared: Arc<Shared>, stderr: R) {
    let mut reader = BufReader::with_capacity(8 * 1024, stderr);
    // Stderr is free-form; a "line" longer than this is cut into pieces.
    let max = shared.limits.log_line_chars.max(16) * 4;
    loop {
        match read_frame(&mut reader, max).await {
            Ok(Some(Frame::Line(bytes))) => {
                shared.log.lock().push(&String::from_utf8_lossy(&bytes))
            }
            Ok(Some(Frame::Oversized { head, .. })) => {
                shared.log.lock().push(&String::from_utf8_lossy(&head))
            }
            Ok(None) | Err(_) => break,
        }
    }
    shared.stderr_done.send_replace(true);
}

impl Shared {
    /// Wait briefly for the rest of stderr. A dying process usually explains
    /// itself there, and callers are shown the log right after the failure.
    /// Bounded: a grandchild holding the pipe open must not delay the report.
    async fn drain_stderr(&self) {
        let mut done = self.stderr_done.subscribe();
        if tokio::time::timeout(STDERR_DRAIN, done.wait_for(|finished| *finished))
            .await
            .is_err()
        {
            tracing::debug!("stderr still open after the server went away");
        }
    }

    fn note(&self, text: &str) {
        self.log.lock().push(&format!("[client] {text}"));
    }

    async fn handle_line(&self, bytes: &[u8]) {
        let trimmed = bytes.trim_ascii();
        if trimmed.is_empty() {
            return;
        }
        let message = match serde_json::from_slice::<Value>(trimmed)
            .map_err(|e| e.to_string())
            .and_then(jsonrpc::classify)
        {
            Ok(message) => message,
            Err(error) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                let snippet: String = String::from_utf8_lossy(trimmed).chars().take(120).collect();
                self.note(&format!("ignored a malformed message ({error}): {snippet}"));
                return;
            }
        };
        match message {
            Incoming::Response {
                id: Some(id),
                outcome,
            } => {
                let pending = self.pending.lock().remove(&id);
                if let Some(pending) = pending {
                    // The caller may have gone away (timeout, cancellation); that is fine.
                    let _ = pending.reply.send(outcome.map_err(McpError::Rpc));
                } else if self.subscriptions.lock().remove(&id) {
                    let reason = match outcome {
                        Ok(_) => "the server ended the subscription".to_string(),
                        Err(error) => format!(
                            "the server refused the subscription: {} ({})",
                            crate::sanitize::sanitize_line(&error.message, 200),
                            error.code
                        ),
                    };
                    // No subscribers is normal.
                    let _ = self.events.send(ServerEvent::SubscriptionEnded { reason });
                }
                // Otherwise: a late answer to a request we stopped waiting for.
            }
            Incoming::Response { id: None, .. } => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note("ignored a response that does not match any request id");
            }
            Incoming::Notification { method, params } => match route_notification(&method, &params)
            {
                Routed::Progress { token, progress } => {
                    if let Some(sink) = self
                        .pending
                        .lock()
                        .get(&token)
                        .and_then(|p| p.progress.clone())
                    {
                        // The caller may have stopped listening; progress is advisory.
                        let _ = sink.send(progress);
                    }
                }
                Routed::Event(event) => {
                    // No subscribers is normal.
                    let _ = self.events.send(event);
                }
                Routed::SubscriptionCancelled(id) => {
                    if self.subscriptions.lock().remove(&id) {
                        // No subscribers is normal.
                        let _ = self.events.send(ServerEvent::SubscriptionEnded {
                            reason: "the server cancelled the subscription".into(),
                        });
                    }
                }
                Routed::Log(line) => self.log.lock().push(&line),
                Routed::Ignored => {}
            },
            Incoming::Request { id, method, .. } => {
                if !self.legacy.load(Ordering::Relaxed) {
                    // Modern servers must not send requests, and a client must not send responses.
                    self.malformed.fetch_add(1, Ordering::Relaxed);
                    self.note(&format!(
                        "ignored a server-initiated request ({})",
                        crate::sanitize::sanitize_line(&method, 80)
                    ));
                    return;
                }
                let reply = if method == "ping" {
                    jsonrpc::result_response(&id, Value::Object(serde_json::Map::new()))
                } else {
                    // Sampling, roots and elicitation are not offered by this client.
                    jsonrpc::error_response(&id, -32601, "Method not found")
                };
                if let Err(error) = self.write(&reply).await {
                    self.note(&format!("could not answer a server request: {error}"));
                }
            }
        }
    }

    fn handle_oversized(&self, head: &[u8], tail: &[u8], total: usize) {
        self.oversized.fetch_add(1, Ordering::Relaxed);
        self.note(&format!(
            "discarded a {total} byte message (limit {})",
            self.limits.max_message_bytes
        ));
        // Fail the request it most likely answered, rather than letting it time out.
        if let Some(id) = jsonrpc::find_id_in_fragments(head, tail)
            && let Some(pending) = self.pending.lock().remove(&id)
        {
            // The caller may have gone away (timeout, cancellation); that is fine.
            let _ = pending.reply.send(Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            }));
        }
    }

    async fn write(&self, message: &Value) -> McpResult<()> {
        let mut text = message.to_string();
        if text.len() > self.limits.max_message_bytes {
            return Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            });
        }
        text.push('\n');
        let mut writer = self.writer.lock().await;
        let Some(stdin) = writer.as_mut() else {
            return Err(McpError::ConnectionClosed(self.closed_reason()));
        };
        let outcome = async {
            stdin.write_all(text.as_bytes()).await?;
            stdin.flush().await
        }
        .await;
        if let Err(error) = outcome {
            *writer = None;
            drop(writer);
            self.drain_stderr().await;
            self.mark_closed(&format!("writing to the server failed: {error}"));
            return Err(McpError::ConnectionClosed(self.closed_reason()));
        }
        Ok(())
    }

    fn closed_reason(&self) -> String {
        self.closed
            .lock()
            .clone()
            .unwrap_or_else(|| "connection closed".into())
    }

    /// Record the end of the connection and fail everything still waiting.
    fn mark_closed(&self, reason: &str) {
        {
            let mut closed = self.closed.lock();
            if closed.is_some() {
                return;
            }
            *closed = Some(reason.to_string());
        }
        let waiting: Vec<Pending> = self.pending.lock().drain().map(|(_, p)| p).collect();
        for pending in waiting {
            // A caller that already gave up has nothing to be told.
            let _ = pending
                .reply
                .send(Err(McpError::ConnectionClosed(reason.to_string())));
        }
        self.subscriptions.lock().clear();
        // No subscribers is normal.
        let _ = self.events.send(ServerEvent::Closed {
            reason: reason.to_string(),
        });
    }

    fn cancelled_notification(id: u64, reason: &str) -> Value {
        jsonrpc::notification(
            "notifications/cancelled",
            Some(serde_json::json!({"requestId": id, "reason": reason})),
        )
    }
}

/// Removes a request from the pending table when its caller stops waiting,
/// and tells the server to stop working on it.
struct PendingGuard {
    shared: Arc<Shared>,
    id: u64,
    reason: &'static str,
    armed: bool,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.shared.pending.lock().remove(&self.id);
        if self.shared.closed.lock().is_some() {
            return;
        }
        // stdio has no per-request stream to close: cancellation is a notification.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let shared = self.shared.clone();
            let message = Shared::cancelled_notification(self.id, self.reason);
            runtime.spawn(async move {
                if let Err(error) = shared.write(&message).await {
                    tracing::debug!(%error, "could not send a cancellation notification");
                }
            });
        }
    }
}

#[async_trait]
impl Transport for StdioTransport {
    async fn request(
        &self,
        method: &str,
        mut params: Value,
        options: RequestOptions,
    ) -> McpResult<Value> {
        if self.is_closed() {
            return Err(McpError::ConnectionClosed(self.shared.closed_reason()));
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        if options.progress.is_some() {
            inject_progress_token(&mut params, id);
        }
        let (reply, response) = oneshot::channel();
        self.shared.pending.lock().insert(
            id,
            Pending {
                reply,
                progress: options.progress.clone(),
            },
        );
        let mut guard = PendingGuard {
            shared: self.shared.clone(),
            id,
            reason: "the caller stopped waiting",
            armed: true,
        };

        if let Err(error) = self
            .shared
            .write(&jsonrpc::request(id, method, params))
            .await
        {
            guard.armed = false;
            self.shared.pending.lock().remove(&id);
            return Err(error);
        }
        tokio::select! {
            outcome = response => {
                guard.armed = false;
                outcome.unwrap_or_else(|_| Err(McpError::ConnectionClosed(self.shared.closed_reason())))
            }
            () = tokio::time::sleep(options.timeout) => {
                guard.reason = "timed out";
                Err(McpError::Timeout { method: method.to_string(), after: options.timeout })
            }
            () = options.cancel.cancelled() => {
                guard.reason = "cancelled by the client";
                Err(McpError::Cancelled)
            }
        }
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        self.shared
            .write(&jsonrpc::notification(method, params))
            .await
    }

    async fn listen(&self, params: Option<Value>) -> McpResult<()> {
        // Legacy servers push change notifications unasked; nothing to open.
        let Some(params) = params else { return Ok(()) };
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        self.shared.subscriptions.lock().insert(id);
        if let Err(error) = self
            .shared
            .write(&jsonrpc::request(id, "subscriptions/listen", params))
            .await
        {
            self.shared.subscriptions.lock().remove(&id);
            return Err(error);
        }
        Ok(())
    }

    fn events(&self) -> broadcast::Receiver<ServerEvent> {
        self.shared.events.subscribe()
    }

    fn set_protocol(&self, state: ProtocolState) {
        self.shared
            .legacy
            .store(state.era == Some(Era::Legacy), Ordering::Relaxed);
    }

    fn is_closed(&self) -> bool {
        self.shared.closed.lock().is_some()
    }

    fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            pid: Some(self.pid),
            log_tail: self.shared.log.lock().tail(),
            malformed_messages: self.shared.malformed.load(Ordering::Relaxed),
            oversized_messages: self.shared.oversized.load(Ordering::Relaxed),
            closed: self.shared.closed.lock().clone(),
        }
    }

    /// Close stdin, give the server a moment to exit, then terminate the whole job.
    async fn close(&self) {
        // Closing stdin is the protocol's shutdown signal.
        self.shared.writer.lock().await.take();
        let Some(mut process) = self.process.lock().await.take() else {
            return;
        };
        match tokio::time::timeout(SHUTDOWN_GRACE, process.child.wait()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, pid = self.pid, "waiting for an MCP server to exit failed")
            }
            Err(_) => tracing::debug!(
                pid = self.pid,
                "MCP server did not exit after stdin closed; terminating it"
            ),
        }
        // Kill whatever is left of the tree, including children the server left behind.
        process.guard.terminate();
        if let Err(error) = process.child.start_kill() {
            // Already exited is the normal case here.
            tracing::trace!(%error, pid = self.pid, "kill after shutdown");
        }
        if tokio::time::timeout(SHUTDOWN_GRACE, process.child.wait())
            .await
            .is_err()
        {
            tracing::error!(pid = self.pid, "MCP server process did not terminate");
        }
        self.shared.drain_stderr().await;
        self.shared.mark_closed("closed by the client");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn frames(input: &[u8], max: usize) -> Vec<Frame> {
        let mut reader = BufReader::with_capacity(16, input);
        let mut out = Vec::new();
        while let Some(frame) = read_frame(&mut reader, max).await.unwrap() {
            out.push(frame);
        }
        out
    }

    #[tokio::test]
    async fn lines_are_framed_and_the_last_unterminated_line_is_kept() {
        let got = frames(b"{\"a\":1}\n\n{\"b\":2}\r\npartial", 1024).await;
        assert_eq!(
            got,
            vec![
                Frame::Line(b"{\"a\":1}".to_vec()),
                Frame::Line(Vec::new()),
                Frame::Line(b"{\"b\":2}\r".to_vec()),
                Frame::Line(b"partial".to_vec())
            ]
        );
    }

    #[tokio::test]
    async fn an_oversized_line_is_dropped_without_buffering_it_and_framing_recovers() {
        let mut input = Vec::new();
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":5,\"result\":\"");
        input.extend(std::iter::repeat_n(b'x', 100_000));
        input.extend_from_slice(b"\"}\n{\"ok\":true}\n");
        let got = frames(&input, 1000).await;
        assert_eq!(got.len(), 2);
        match &got[0] {
            Frame::Oversized { head, tail, total } => {
                assert_eq!(*total, input.len() - "{\"ok\":true}\n".len() - 1);
                assert!(head.len() <= FRAGMENT && tail.len() <= FRAGMENT);
                assert_eq!(jsonrpc::find_id_in_fragments(head, tail), Some(5));
            }
            other => panic!("expected an oversized frame, got {other:?}"),
        }
        assert_eq!(got[1], Frame::Line(b"{\"ok\":true}".to_vec()));
    }
}
