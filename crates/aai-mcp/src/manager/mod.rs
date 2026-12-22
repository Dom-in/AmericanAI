//! [`McpManager`]: the service the rest of the application talks to.
//!
//! It owns the configured servers, their connections, the user's review of
//! every tool, and the audit trail. Its rules, in one place:
//!
//! * a server's tools are exposed only if the server is enabled, the caller
//!   is in its scope, and the tool is enabled *and* its current definition is
//!   the one the user approved;
//! * a local server is started only after the user approved its exact launch
//!   spec, and only when something actually needs it (lazy), and it is shut
//!   down again after sitting idle;
//! * every call attempt is audited, including the refused ones.

mod calls;
mod connections;
mod gate;
mod tools;
mod workforce;

pub use calls::{CallApproval, CallPreview, CallRequest};
pub use connections::{ConnectionState, LaunchStatus, ServerStatus};
pub use gate::CallGate;
pub use tools::{McpToolInfo, ToolSyncReport};
pub use workforce::{WorkforceApproval, WorkforceServer, WorkforceState, WorkforceTool};

use crate::config::{McpServer, McpServerId, McpServerPatch, McpTransport, NewMcpServer, validate};
use crate::error::{McpError, McpResult};
use crate::import::{ImportOptions, ImportedSecret, RequiredSecret, parse_mcp_config};
use crate::model_view::TokenSettings;
use crate::namespace::{slugify, unique_slug};
use crate::oauth::SignIns;
use crate::protocol::types::ToolLimits;
use crate::result::ResultLimits;
use crate::secrets::SecretLookup;
use crate::store::{LaunchApproval, McpCallRecord, McpLogEntry, McpStore};
use crate::transport::TransportLimits;
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use connections::Slot;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use uuid::Uuid;

/// Tunables of the MCP subsystem.
#[derive(Debug, Clone)]
pub struct McpConfig {
    pub client_name: String,
    pub client_version: String,
    pub transport_limits: TransportLimits,
    /// Hard caps on every result. The text a caller gets is further capped by
    /// [`crate::TokenCaps::result_text_bytes`] from `token_settings`.
    pub result_limits: ResultLimits,
    pub tool_limits: ToolLimits,
    /// What models are shown of tools and results, with per-server overrides.
    pub token_settings: TokenSettings,
    /// Wait for `server/discover` before treating a server as legacy.
    pub probe_timeout: Duration,
    /// Timeout of handshake and listing requests.
    pub request_timeout: Duration,
    /// TCP/TLS connect timeout for HTTP servers.
    pub connect_timeout: Duration,
    /// Default hard limit of one tool call.
    pub call_timeout: Duration,
    /// Largest serialised arguments object accepted for a call.
    pub max_argument_bytes: usize,
    /// A connection unused for this long is shut down.
    pub idle_timeout: Duration,
    /// How long a tool list is trusted when the server gives no `ttlMs` (it is refreshed before the next call after that).
    pub tool_list_ttl: Duration,
    /// Names of built-in tools; no external tool may be exposed under one of them.
    pub reserved_tool_names: Vec<String>,
    /// First delay after a second consecutive failure; doubles up to `backoff_max`.
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// A connection that lived this long counts as healthy and resets the failure count.
    pub healthy_after: Duration,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            client_name: "AmericanAI".into(),
            client_version: env!("CARGO_PKG_VERSION").into(),
            transport_limits: TransportLimits::default(),
            result_limits: ResultLimits::default(),
            tool_limits: ToolLimits::default(),
            token_settings: TokenSettings::default(),
            probe_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            call_timeout: Duration::from_secs(120),
            max_argument_bytes: 1024 * 1024,
            idle_timeout: Duration::from_secs(600),
            tool_list_ttl: Duration::from_secs(300),
            reserved_tool_names: Vec::new(),
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            healthy_after: Duration::from_secs(30),
        }
    }
}

/// What an import created and what the application still has to do.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub servers: Vec<McpServer>,
    /// Credentials found in clear; store each under its reference.
    pub secrets_found: Vec<ImportedSecret>,
    /// References the user still has to supply values for.
    pub secrets_required: Vec<RequiredSecret>,
    pub warnings: Vec<String>,
}

pub(crate) struct Inner {
    pub(crate) store: McpStore,
    pub(crate) bus: EventBus,
    pub(crate) secrets: Arc<dyn SecretLookup>,
    pub(crate) config: McpConfig,
    pub(crate) slots: Mutex<HashMap<McpServerId, Arc<Slot>>>,
    pub(crate) reaper_started: AtomicBool,
    /// Set by [`McpManager::with_token_store`].
    pub(crate) sign_ins: OnceLock<Arc<SignIns>>,
    /// Set by [`McpManager::with_call_gate`].
    pub(crate) gate: OnceLock<Arc<dyn CallGate>>,
}

/// Cloneable handle to the MCP subsystem.
#[derive(Clone)]
pub struct McpManager {
    pub(crate) inner: Arc<Inner>,
}

impl McpManager {
    pub fn new(db: &Db, bus: EventBus, secrets: Arc<dyn SecretLookup>, config: McpConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                store: McpStore::new(db.pool().clone()),
                bus,
                secrets,
                config,
                slots: Mutex::new(HashMap::new()),
                reaper_started: AtomicBool::new(false),
                sign_ins: OnceLock::new(),
                gate: OnceLock::new(),
            }),
        }
    }

    // --- servers -----------------------------------------------------------

    pub async fn add_server(&self, new: NewMcpServer) -> McpResult<McpServer> {
        let taken: HashSet<String> = self
            .inner
            .store
            .list_servers()
            .await?
            .into_iter()
            .map(|s| s.slug)
            .collect();
        let slug = unique_slug(&slugify(&new.name), &taken);
        self.insert_server(new, slug).await
    }

    async fn insert_server(&self, new: NewMcpServer, slug: String) -> McpResult<McpServer> {
        validate(&new.name, &new.transport)?;
        let now = aai_core::now();
        let server = McpServer {
            id: McpServerId::new(),
            name: new.name.trim().to_string(),
            slug,
            transport: new.transport,
            enabled: new.enabled,
            scope: new.scope,
            trust: new.trust,
            tool_defaults: new.tool_defaults,
            this_pc_only: false,
            created_at: now,
            updated_at: now,
            last_connected_at: None,
            last_error: None,
            last_error_at: None,
        };
        self.inner.store.insert_server(&server).await?;
        self.inner
            .record(
                server.id,
                "server_added",
                format!("MCP server {} added", server.name),
                json!({"transport": server.transport.kind(), "slug": server.slug}),
            )
            .await;
        Ok(server)
    }

    /// Change a server. Changing the transport drops the connection, and for
    /// a local server invalidates the launch approval (it is bound to the old spec).
    pub async fn update_server(
        &self,
        id: McpServerId,
        patch: McpServerPatch,
    ) -> McpResult<McpServer> {
        let mut server = self.get_server(id).await?;
        let transport_changed = patch
            .transport
            .as_ref()
            .is_some_and(|t| *t != server.transport);
        if let Some(name) = patch.name {
            server.name = name.trim().to_string();
        }
        if let Some(transport) = patch.transport {
            server.transport = transport;
        }
        if let Some(enabled) = patch.enabled {
            server.enabled = enabled;
        }
        if let Some(scope) = patch.scope {
            server.scope = scope;
        }
        if let Some(trust) = patch.trust {
            server.trust = trust;
        }
        if let Some(defaults) = patch.tool_defaults {
            server.tool_defaults = defaults;
        }
        if let Some(this_pc_only) = patch.this_pc_only {
            server.this_pc_only = this_pc_only;
        }
        validate(&server.name, &server.transport)?;
        server.updated_at = aai_core::now();
        self.inner.store.update_server(&server).await?;
        if transport_changed || !server.enabled {
            self.disconnect(id).await?;
        }
        if transport_changed {
            self.inner.store.clear_memo(id).await?;
            self.inner.reset_backoff(id);
        }
        self.inner
            .record(
                id,
                "server_updated",
                format!("MCP server {} updated", server.name),
                json!({
                    "transport_changed": transport_changed,
                    "enabled": server.enabled,
                    "this_pc_only": server.this_pc_only,
                }),
            )
            .await;
        Ok(server)
    }

    /// Remove a server, signing out of it first.
    pub async fn remove_server(&self, id: McpServerId) -> McpResult<()> {
        let server = self.get_server(id).await?;
        self.sign_out(id).await?;
        self.disconnect(id).await?;
        self.inner.store.delete_server(id).await?;
        self.inner.slots.lock().remove(&id);
        self.inner
            .record(
                id,
                "server_removed",
                format!("MCP server {} removed", server.name),
                json!({}),
            )
            .await;
        Ok(())
    }

    pub async fn get_server(&self, id: McpServerId) -> McpResult<McpServer> {
        self.inner
            .store
            .get_server(id)
            .await?
            .ok_or_else(|| McpError::not_found("mcp server", id))
    }

    pub async fn list_servers(&self) -> McpResult<Vec<McpServer>> {
        self.inner.store.list_servers().await
    }

    /// Create servers from a pasted `mcpServers` configuration. Imported
    /// servers are ordinary new servers: no tool is enabled and no local
    /// program is approved to run.
    pub async fn import_config(
        &self,
        json: &str,
        options: &ImportOptions,
    ) -> McpResult<ImportReport> {
        let taken: HashSet<String> = self
            .inner
            .store
            .list_servers()
            .await?
            .into_iter()
            .map(|s| s.slug)
            .collect();
        let parsed = parse_mcp_config(json, options, &taken)?;
        let mut servers = Vec::new();
        for entry in parsed.servers {
            servers.push(self.insert_server(entry.server, entry.slug).await?);
        }
        Ok(ImportReport {
            servers,
            secrets_found: parsed.secrets_found,
            secrets_required: parsed.secrets_required,
            warnings: parsed.warnings,
        })
    }

    // --- launch approval -----------------------------------------------------

    /// Whether the server may be started, and what exactly would run.
    pub async fn launch_status(&self, id: McpServerId) -> McpResult<LaunchStatus> {
        let server = self.get_server(id).await?;
        self.inner.launch_status(&server).await
    }

    /// Record the user's approval to run the server's current launch spec.
    /// `spec_hash` must be the hash the user was shown ([`LaunchStatus::spec_hash`]),
    /// so an approval can never apply to a command that changed in between.
    pub async fn approve_launch(
        &self,
        id: McpServerId,
        spec_hash: &str,
        approved_by: &str,
    ) -> McpResult<()> {
        let server = self.get_server(id).await?;
        let McpTransport::Stdio(config) = &server.transport else {
            return Err(McpError::Invalid(
                "only local (stdio) servers need a launch approval".into(),
            ));
        };
        let current = config.launch_spec_hash()?;
        if current != spec_hash {
            return Err(McpError::Conflict(
                "the launch command changed since it was shown; review it again".into(),
            ));
        }
        let approval = LaunchApproval {
            spec_hash: current.clone(),
            approved_by: approved_by.to_string(),
            approved_at: aai_core::now(),
        };
        self.inner.store.set_launch_approval(id, &approval).await?;
        self.inner.reset_backoff(id);
        self.inner
            .record(
                id,
                "launch_approved",
                format!("Launch of MCP server {} approved by {approved_by}", server.name),
                json!({"spec_hash": current, "command": config.display_command(), "approved_by": approved_by}),
            )
            .await;
        Ok(())
    }

    /// Withdraw the approval; the server is stopped and cannot start again until re-approved.
    pub async fn revoke_launch(&self, id: McpServerId) -> McpResult<()> {
        let server = self.get_server(id).await?;
        self.disconnect(id).await?;
        self.inner.store.clear_launch_approval(id).await?;
        self.inner
            .record(
                id,
                "launch_revoked",
                format!("Launch approval of MCP server {} revoked", server.name),
                json!({}),
            )
            .await;
        Ok(())
    }

    // --- audit -----------------------------------------------------------------

    /// Tool call attempts, newest first.
    pub async fn calls(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpCallRecord>> {
        self.inner.store.calls(server, limit).await
    }

    /// Security-relevant events (approvals, changed definitions, crashes), newest first.
    pub async fn security_log(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpLogEntry>> {
        self.inner.store.log(server, limit).await
    }
}

impl Inner {
    /// Write a log entry and publish it on the event bus.
    pub(crate) async fn record(
        &self,
        server: McpServerId,
        kind: &str,
        summary: String,
        detail: Value,
    ) {
        record_event(&self.store, &self.bus, server, kind, summary, detail).await;
    }
}

/// Write a log entry and publish it on the event bus.
///
/// `aai_core::EventKind` has no MCP variants, so events are published as
/// `SettingsChanged` with `payload.source == "mcp"` and the specific kind
/// in `payload.event`. A failure to persist the entry is logged, not
/// propagated: the action it describes has already happened.
pub(crate) async fn record_event(
    store: &McpStore,
    bus: &EventBus,
    server: McpServerId,
    kind: &str,
    summary: String,
    mut detail: Value,
) {
    let entry = McpLogEntry {
        id: Uuid::now_v7(),
        server_id: server,
        kind: kind.to_string(),
        summary: summary.clone(),
        detail: detail.clone(),
        at: aai_core::now(),
    };
    if let Err(error) = store.insert_log(&entry).await {
        tracing::error!(%error, kind, "failed to persist an MCP log entry");
    }
    if let Value::Object(map) = &mut detail {
        map.insert("source".into(), json!("mcp"));
        map.insert("event".into(), json!(kind));
        map.insert("server_id".into(), json!(server));
    }
    bus.publish(Event::new(EventKind::SettingsChanged, summary, detail));
}
