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

impl Inner {
    pub(crate) fn slot(&self, id: McpServerId) -> Arc<Slot> {
        self.slots
            .lock()
            .entry(id)
            .or_insert_with(|| Arc::new(Slot::new(self.config.tool_list_ttl)))
            .clone()
    }

    pub(crate) fn reset_backoff(&self, id: McpServerId) {
        if let Some(slot) = self.slots.lock().get(&id) {
            slot.mark_healthy();
        }
    }

    pub(crate) async fn launch_status(&self, server: &McpServer) -> McpResult<LaunchStatus> {
        let McpTransport::Stdio(config) = &server.transport else {
            return Ok(LaunchStatus {
                required: false,
                approved: true,
                spec_hash: None,
                command: None,
                working_dir: None,
                env_names: Vec::new(),
                approved_by: None,
                approved_at: None,
            });
        };
        let hash = config.launch_spec_hash()?;
        let approval = self
            .store
            .launch_approval(server.id)
            .await?
            .filter(|a| a.spec_hash == hash);
        let mut env_names: Vec<String> = config
            .env
            .keys()
            .chain(config.env_passthrough.iter())
            .cloned()
            .collect();
        env_names.sort();
        env_names.dedup();
        Ok(LaunchStatus {
            required: true,
            approved: approval.is_some(),
            spec_hash: Some(hash),
            command: Some(config.display_command()),
            working_dir: config.working_dir.as_ref().map(|p| p.display().to_string()),
            env_names,
            approved_by: approval.as_ref().map(|a| a.approved_by.clone()),
            approved_at: approval.map(|a| a.approved_at),
        })
    }

    /// Build the transport for a server, resolving secrets at this moment only.
    fn open_transport(&self, server: &McpServer) -> McpResult<(Arc<dyn Transport>, bool)> {
        match &server.transport {
            McpTransport::Stdio(config) => {
                let mut configured = BTreeMap::new();
                for (name, template) in &config.env {
                    configured.insert(name.clone(), template.resolve(&*self.secrets)?);
                }
                let env = build_env(
                    parent_env(),
                    config.env_inherit,
                    &config.env_passthrough,
                    &configured,
                );
                let args = config
                    .args
                    .iter()
                    .map(|a| a.resolve(&*self.secrets))
                    .collect::<McpResult<Vec<_>>>()?;
                if let Some(cwd) = &config.working_dir
                    && !cwd.is_dir()
                {
                    return Err(McpError::Spawn(format!(
                        "working directory {} does not exist",
                        cwd.display()
                    )));
                }
                let program =
                    resolve_program(&config.command, &env, config.working_dir.as_deref())?;
                let spec = ProcessSpec {
                    program,
                    args,
                    cwd: config.working_dir.clone(),
                    env,
                };
                Ok((
                    Arc::new(StdioTransport::start(&spec, self.config.transport_limits)?),
                    false,
                ))
            }
            McpTransport::Http(config) => {
                let mut headers = Vec::new();
                for (name, template) in &config.headers {
                    headers.push((name.clone(), template.resolve(&*self.secrets)?));
                }
                if let HttpAuth::Bearer { token } = &config.auth {
                    let value = self
                        .secrets
                        .lookup(token)
                        .map_err(McpError::Secret)?
                        .ok_or_else(|| McpError::SecretMissing(token.to_string()))?;
                    headers.push(("Authorization".to_string(), format!("Bearer {value}")));
                }
                Ok((
                    Arc::new(HttpTransport::new(
                        &config.url,
                        headers,
                        self.config.transport_limits,
                        self.config.connect_timeout,
                    )?),
                    true,
                ))
            }
        }
    }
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

    /// Return the live connection, starting the server if necessary.
    pub(crate) async fn ensure_connected(&self, server: &McpServer) -> McpResult<Arc<Connection>> {
        let slot = self.inner.slot(server.id);
        let mut guard = slot.conn.lock().await;
        if let Some(conn) = guard.as_ref() {
            if !conn.client.is_closed() {
                slot.touch();
                return Ok(conn.clone());
            }
            let reason = conn
                .client
                .diagnostics()
                .closed
                .unwrap_or_else(|| "connection closed".into());
            self.note_crash(server.id, &slot, conn, &reason).await;
            *guard = None;
        }
        if !server.enabled {
            return Err(McpError::ServerDisabled(server.name.clone()));
        }
        let launch = self.inner.launch_status(server).await?;
        if launch.required && !launch.approved {
            return Err(McpError::LaunchApprovalRequired {
                server: server.name.clone(),
                spec_hash: launch.spec_hash.unwrap_or_default(),
            });
        }
        if let Some(retry_after) = slot.backoff_remaining() {
            return Err(McpError::Backoff { retry_after });
        }
        match self.open(server, &slot).await {
            Ok(conn) => {
                *guard = Some(conn.clone());
                slot.touch();
                Ok(conn)
            }
            Err(error) => {
                // Misconfiguration is the user's to fix; retrying on a timer would not help.
                let user_fixable = matches!(
                    error,
                    McpError::SecretMissing(_)
                        | McpError::Secret(_)
                        | McpError::Invalid(_)
                        | McpError::Auth { .. }
                );
                let delay = if user_fixable {
                    Duration::ZERO
                } else {
                    slot.fail(
                        self.inner.config.backoff_base,
                        self.inner.config.backoff_max,
                    )
                };
                let text = sanitize_line(&error.to_string(), 500);
                if let Err(store_error) = self.inner.store.record_error(server.id, &text).await {
                    tracing::error!(error = %store_error, "failed to record an MCP connection error");
                }
                self.inner
                    .record(
                        server.id,
                        "server_connect_failed",
                        format!("MCP server {} failed to connect: {text}", server.name),
                        json!({"error": text, "kind": error.kind(), "retry_in_ms": delay.as_millis() as u64}),
                    )
                    .await;
                Err(error)
            }
        }
    }

    /// Start the transport, negotiate, and bring the tool review state up to date.
    async fn open(&self, server: &McpServer, slot: &Slot) -> McpResult<Arc<Connection>> {
        let memo = self.inner.store.memo(server.id).await?;
        let (transport, is_http) = self.inner.open_transport(server)?;
        let config = &self.inner.config;
        let options = ClientOptions {
            client_name: config.client_name.clone(),
            client_version: config.client_version.clone(),
            era_hint: memo.era_hint,
            probe_timeout: config.probe_timeout,
            request_timeout: config.request_timeout,
            tool_limits: config.tool_limits,
            mirror_param_headers: is_http,
            ..ClientOptions::default()
        };
        // Subscribe before negotiating so no event of this connection is missed.
        let events = transport.events();
        let client = match McpClient::connect(transport.clone(), options).await {
            Ok(client) => client,
            Err(error) => {
                transport.close().await;
                slot.state.lock().last_log_tail = transport.diagnostics().log_tail;
                return Err(error);
            }
        };
        let conn = Arc::new(Connection {
            client,
            connected_at: Instant::now(),
            closing: AtomicBool::new(false),
            crash_noted: AtomicBool::new(false),
            watcher: Mutex::new(None),
        });
        let session = conn.client.session();
        self.inner
            .store
            .record_connected(
                server.id,
                session.era,
                &session.version,
                session.server_info.as_ref(),
            )
            .await?;

        if let Err(error) = self.sync_tools_on(server, slot, &conn).await {
            conn.closing.store(true, Ordering::Relaxed);
            conn.client.close().await;
            slot.state.lock().last_log_tail = conn.client.diagnostics().log_tail;
            return Err(error);
        }
        if let Err(error) = conn.client.watch_tool_list().await {
            tracing::debug!(%error, server = %server.name, "could not subscribe to tool list changes");
        }
        let watcher = tokio::spawn(watch(
            Arc::downgrade(&self.inner),
            server.id,
            Arc::downgrade(&conn),
            events,
        ));
        *conn.watcher.lock() = Some(watcher);
        self.start_reaper();
        self.inner
            .record(
                server.id,
                "server_connected",
                format!("MCP server {} connected ({})", server.name, session.version),
                json!({"protocol_version": session.version, "era": session.era, "pid": conn.client.diagnostics().pid}),
            )
            .await;
        Ok(conn)
    }

    /// Record an unexpected end of a connection, once, and schedule the restart.
    pub(crate) async fn note_crash(
        &self,
        server_id: McpServerId,
        slot: &Slot,
        conn: &Connection,
        reason: &str,
    ) {
        if conn.closing.load(Ordering::Relaxed) || conn.crash_noted.swap(true, Ordering::Relaxed) {
            return;
        }
        let config = &self.inner.config;
        if conn.connected_at.elapsed() >= config.healthy_after {
            slot.mark_healthy();
        }
        let delay = slot.fail(config.backoff_base, config.backoff_max);
        let log_tail = conn.client.diagnostics().log_tail;
        {
            let mut state = slot.state.lock();
            state.last_log_tail = log_tail.clone();
            state.tools_synced_at = None;
        }
        let reason = sanitize_line(reason, 300);
        if let Err(error) = self.inner.store.record_error(server_id, &reason).await {
            tracing::error!(%error, "failed to record an MCP server crash");
        }
        let recent: Vec<&String> = log_tail.iter().rev().take(20).rev().collect();
        self.inner
            .record(
                server_id,
                "server_crashed",
                format!("MCP server connection ended unexpectedly: {reason}"),
                json!({"reason": reason, "log_tail": recent, "restart_in_ms": delay.as_millis() as u64}),
            )
            .await;
    }

    /// Start the background task that shuts idle connections down.
    fn start_reaper(&self) {
        if self.inner.reaper_started.swap(true, Ordering::Relaxed) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        let idle = self.inner.config.idle_timeout;
        let tick = (idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(30));
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(tick).await;
                let Some(inner) = weak.upgrade() else { break };
                let manager = McpManager { inner };
                let slots: Vec<(McpServerId, Arc<Slot>)> = manager
                    .inner
                    .slots
                    .lock()
                    .iter()
                    .map(|(id, slot)| (*id, slot.clone()))
                    .collect();
                for (id, slot) in slots {
                    let is_idle = {
                        let state = slot.state.lock();
                        state.in_flight == 0 && state.last_used.elapsed() >= idle
                    };
                    if !is_idle {
                        continue;
                    }
                    // `try_lock`: a connection being opened right now is not idle.
                    let Ok(mut guard) = slot.conn.try_lock() else {
                        continue;
                    };
                    if let Some(conn) = guard.take() {
                        tracing::debug!(server = %id, "shutting down an idle MCP server");
                        manager.close_connection(&slot, &conn).await;
                    }
                }
            }
        });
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

/// Follow one connection's events: resync tools when the list changes, and
/// record the crash when the connection ends on its own.
async fn watch(
    inner: Weak<Inner>,
    server_id: McpServerId,
    conn: Weak<Connection>,
    mut events: broadcast::Receiver<ServerEvent>,
) {
    loop {
        let event = events.recv().await;
        let Some(inner) = inner.upgrade() else { break };
        let manager = McpManager { inner };
        match event {
            // After lagging we cannot know what was missed, so assume the list changed.
            Ok(ServerEvent::ToolsListChanged) | Err(broadcast::error::RecvError::Lagged(_)) => {
                // Only this live connection is resynced; a dead one is never restarted from here.
                let Some(conn) = conn.upgrade() else { break };
                let slot = manager.inner.slot(server_id);
                let outcome = match manager.get_server(server_id).await {
                    Ok(server) => manager
                        .sync_tools_on(&server, &slot, &conn)
                        .await
                        .map(|_| ()),
                    Err(error) => Err(error),
                };
                if let Err(error) = outcome {
                    tracing::warn!(%error, server = %server_id, "refreshing MCP tools after a change notification failed");
                }
            }
            Ok(ServerEvent::Closed { reason }) => {
                if let Some(conn) = conn.upgrade() {
                    let slot = manager.inner.slot(server_id);
                    manager.note_crash(server_id, &slot, &conn, &reason).await;
                }
                break;
            }
            Ok(ServerEvent::SubscriptionEnded { reason }) => {
                tracing::debug!(server = %server_id, %reason, "MCP change notifications ended; the tool list is refreshed on a timer instead");
            }
            Ok(_) => {}
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_restarts_once_immediately_then_doubles_to_the_cap() {
        let slot = Slot::new(Duration::from_secs(1));
        let (base, max) = (Duration::from_secs(1), Duration::from_secs(10));
        let delays: Vec<u64> = (0..7).map(|_| slot.fail(base, max).as_secs()).collect();
        assert_eq!(delays, [0, 1, 2, 4, 8, 10, 10]);
        assert!(slot.backoff_remaining().is_some());
        slot.mark_healthy();
        assert!(slot.backoff_remaining().is_none());
        assert_eq!(slot.fail(base, max), Duration::ZERO);
    }
}
