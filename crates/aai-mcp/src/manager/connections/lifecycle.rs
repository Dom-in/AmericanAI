//! Starting, crash handling and idle shutdown of connections.

use super::*;

impl McpManager {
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
                        | McpError::SignInNeeded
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
    pub(super) async fn open(&self, server: &McpServer, slot: &Slot) -> McpResult<Arc<Connection>> {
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
    pub(super) fn start_reaper(&self) {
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
}
