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

mod reader;
mod shared;
use reader::*;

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
#[path = "stdio_tests.rs"]
mod tests;
