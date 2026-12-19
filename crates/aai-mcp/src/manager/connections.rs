//! Connection lifecycle: lazy start, launch approval, crash handling with
//! backoff, idle shutdown, and status reporting.

use super::{Inner, McpManager};
use crate::client::{ClientOptions, McpClient};
use crate::config::{HttpAuth, McpServer, McpServerId, McpTransport, TrustLevel};
use crate::error::{McpError, McpResult};
use crate::policy::ApprovalState;
use crate::protocol::types::Implementation;
use crate::protocol::version::Era;
use crate::sanitize::{sanitize_line, sanitize_text};
use crate::transport::env::{build_env, parent_env};
use crate::transport::http::HttpTransport;
use crate::transport::process::{ProcessSpec, resolve_program};
use crate::transport::stdio::StdioTransport;
use crate::transport::{ServerEvent, Transport};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

mod launch;
mod lifecycle;
mod watch;
use watch::*;

/// A live connection to one server.
pub(crate) struct Connection {
    pub client: McpClient,
    pub connected_at: Instant,
    /// Set when the application itself is closing the connection.
    closing: AtomicBool,
    /// Ensures an unexpected close is recorded exactly once.
    crash_noted: AtomicBool,
    watcher: Mutex<Option<JoinHandle<()>>>,
}

/// Bookkeeping for one server that outlives individual connections.
pub(crate) struct SlotState {
    /// Consecutive failures to start, or crashes shortly after starting.
    failures: u32,
    retry_at: Option<Instant>,
    pub last_used: Instant,
    pub in_flight: usize,
    /// Log lines of the most recent connection that ended.
    last_log_tail: Vec<String>,
    pub tools_synced_at: Option<Instant>,
    pub tools_ttl: Duration,
    /// What the most recent tool sync found.
    pub last_sync: Option<super::ToolSyncReport>,
}

pub(crate) struct Slot {
    /// Held while connecting, so a server is never started twice concurrently.
    pub conn: tokio::sync::Mutex<Option<Arc<Connection>>>,
    /// Held while the tool table of this server is being reconciled.
    pub sync: tokio::sync::Mutex<()>,
    pub state: Mutex<SlotState>,
}

impl Slot {
    fn new(tools_ttl: Duration) -> Self {
        Self {
            conn: tokio::sync::Mutex::new(None),
            sync: tokio::sync::Mutex::new(()),
            state: Mutex::new(SlotState {
                failures: 0,
                retry_at: None,
                last_used: Instant::now(),
                in_flight: 0,
                last_log_tail: Vec::new(),
                tools_synced_at: None,
                tools_ttl,
                last_sync: None,
            }),
        }
    }

    fn backoff_remaining(&self) -> Option<Duration> {
        let retry_at = self.state.lock().retry_at?;
        retry_at
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
    }

    /// Count a failure and schedule the earliest restart: immediately after
    /// the first, then `base`, `2*base`, ... up to `max`.
    fn fail(&self, base: Duration, max: Duration) -> Duration {
        let mut state = self.state.lock();
        state.failures = state.failures.saturating_add(1);
        let delay = if state.failures <= 1 {
            Duration::ZERO
        } else {
            base.saturating_mul(1u32 << (state.failures - 2).min(16))
                .min(max)
        };
        state.retry_at = Some(Instant::now() + delay);
        delay
    }

    pub fn mark_healthy(&self) {
        let mut state = self.state.lock();
        state.failures = 0;
        state.retry_at = None;
    }

    pub fn touch(&self) {
        self.state.lock().last_used = Instant::now();
    }
}

/// Where a server's connection stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Disabled,
    /// A local server whose current launch spec the user has not approved.
    NeedsLaunchApproval,
    /// Not running; it will be started on first use.
    Disconnected,
    Connecting,
    Connected,
    /// Failing repeatedly; waiting before the next start.
    Backoff,
}

/// Whether a local server may be started, and what would run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchStatus {
    /// False for remote (HTTP) servers, which launch nothing.
    pub required: bool,
    /// The current launch spec is approved.
    pub approved: bool,
    /// Hash of the current launch spec; pass it to `approve_launch`.
    pub spec_hash: Option<String>,
    /// The command line with secrets shown as references, for the approval prompt.
    pub command: Option<String>,
    pub working_dir: Option<String>,
    /// Environment variable names the server would be given (configured and explicitly passed through).
    pub env_names: Vec<String>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
}

/// Health of one server, for display. Server-supplied text is sanitised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerStatus {
    pub server_id: McpServerId,
    pub name: String,
    pub slug: String,
    pub transport: String,
    pub state: ConnectionState,
    pub connected: bool,
    pub era: Option<Era>,
    pub protocol_version: Option<String>,
    /// Self-reported by the server; display only.
    pub server_info: Option<Implementation>,
    /// The server's usage instructions; only surfaced for `Trusted` servers.
    pub instructions: Option<String>,
    pub tool_count: usize,
    pub enabled_tool_count: usize,
    pub pending_review_count: usize,
    /// Tools whose definition changed after approval.
    pub changed_tool_count: usize,
    pub last_connected_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    /// Recent stderr lines of a local server and client notes about it.
    pub log_tail: Vec<String>,
    pub pid: Option<u32>,
    pub malformed_messages: u64,
    pub oversized_messages: u64,
    pub retry_in_ms: Option<u64>,
    pub launch: LaunchStatus,
}

impl McpManager {
    /// Connect now (normally connections are made on first use). Requires the
    /// same approvals as any other start.
    pub async fn connect(&self, id: McpServerId) -> McpResult<ServerStatus> {
        let server = self.get_server(id).await?;
        self.ensure_connected(&server).await?;
        self.status(id).await
    }

    /// Shut a server's connection down cleanly. It reconnects on next use.
    pub async fn disconnect(&self, id: McpServerId) -> McpResult<()> {
        let slot = self.inner.slots.lock().get(&id).cloned();
        let Some(slot) = slot else { return Ok(()) };
        let conn = slot.conn.lock().await.take();
        if let Some(conn) = conn {
            self.close_connection(&slot, &conn).await;
        }
        Ok(())
    }

    /// Disconnect every server. Call before the application exits.
    pub async fn shutdown(&self) {
        let ids: Vec<McpServerId> = self.inner.slots.lock().keys().copied().collect();
        for id in ids {
            if let Err(error) = self.disconnect(id).await {
                tracing::warn!(%error, server = %id, "failed to disconnect an MCP server during shutdown");
            }
        }
    }

    async fn close_connection(&self, slot: &Slot, conn: &Connection) {
        conn.closing.store(true, Ordering::Relaxed);
        if let Some(watcher) = conn.watcher.lock().take() {
            watcher.abort();
        }
        conn.client.close().await;
        let mut state = slot.state.lock();
        state.last_log_tail = conn.client.diagnostics().log_tail;
        state.tools_synced_at = None;
    }

    pub async fn status(&self, id: McpServerId) -> McpResult<ServerStatus> {
        let server = self.get_server(id).await?;
        self.status_of(&server).await
    }

    pub async fn statuses(&self) -> McpResult<Vec<ServerStatus>> {
        let mut out = Vec::new();
        for server in self.list_servers().await? {
            out.push(self.status_of(&server).await?);
        }
        Ok(out)
    }

    async fn status_of(&self, server: &McpServer) -> McpResult<ServerStatus> {
        let launch = self.inner.launch_status(server).await?;
        let memo = self.inner.store.memo(server.id).await?;
        let tools = self.inner.store.tools_of(server.id).await?;
        let present: Vec<_> = tools.iter().filter(|t| t.present).collect();
        let slot = self.inner.slots.lock().get(&server.id).cloned();

        let mut connecting = false;
        let mut live: Option<Arc<Connection>> = None;
        if let Some(slot) = &slot {
            match slot.conn.try_lock() {
                Ok(guard) => live = guard.as_ref().filter(|c| !c.client.is_closed()).cloned(),
                Err(_) => connecting = true,
            }
        }
        let retry_in = slot.as_ref().and_then(|s| s.backoff_remaining());
        let state = if !server.enabled {
            ConnectionState::Disabled
        } else if launch.required && !launch.approved {
            ConnectionState::NeedsLaunchApproval
        } else if live.is_some() {
            ConnectionState::Connected
        } else if connecting {
            ConnectionState::Connecting
        } else if retry_in.is_some() {
            ConnectionState::Backoff
        } else {
            ConnectionState::Disconnected
        };

        let session = live.as_ref().map(|c| c.client.session());
        let diagnostics = live.as_ref().map(|c| c.client.diagnostics());
        let log_tail = match &diagnostics {
            Some(d) => d.log_tail.clone(),
            None => slot
                .as_ref()
                .map(|s| s.state.lock().last_log_tail.clone())
                .unwrap_or_default(),
        };
        let clean_info = |info: Implementation| Implementation {
            name: sanitize_line(&info.name, 100),
            version: sanitize_line(&info.version, 50),
        };
        Ok(ServerStatus {
            server_id: server.id,
            name: server.name.clone(),
            slug: server.slug.clone(),
            transport: server.transport.kind().to_string(),
            state,
            connected: live.is_some(),
            era: session.as_ref().map(|s| s.era).or(memo.era_hint),
            protocol_version: session
                .as_ref()
                .map(|s| s.version.clone())
                .or(memo.protocol_version),
            server_info: session
                .as_ref()
                .and_then(|s| s.server_info.clone())
                .or(memo.server_info)
                .map(clean_info),
            instructions: session
                .as_ref()
                .filter(|_| server.trust == TrustLevel::Trusted)
                .and_then(|s| s.instructions.as_deref())
                .map(|text| sanitize_text(text, server.trust.description_limit())),
            tool_count: present.len(),
            enabled_tool_count: present
                .iter()
                .filter(|t| t.policy.enabled && t.approval_state() == ApprovalState::Approved)
                .count(),
            pending_review_count: present
                .iter()
                .filter(|t| t.approval_state() == ApprovalState::PendingReview)
                .count(),
            changed_tool_count: present
                .iter()
                .filter(|t| t.approval_state() == ApprovalState::DefinitionChanged)
                .count(),
            last_connected_at: server.last_connected_at,
            last_error: server.last_error.clone(),
            last_error_at: server.last_error_at,
            log_tail,
            pid: diagnostics.as_ref().and_then(|d| d.pid),
            malformed_messages: diagnostics.as_ref().map_or(0, |d| d.malformed_messages),
            oversized_messages: diagnostics.as_ref().map_or(0, |d| d.oversized_messages),
            retry_in_ms: retry_in.map(|d| d.as_millis() as u64),
            launch,
        })
    }
}

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
