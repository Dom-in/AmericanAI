//! Tool discovery, review and exposure.
//!
//! The tool table is the meeting point of two parties: the server says what
//! tools exist and how it describes them; the user says which of them may be
//! used and how. This module reconciles the first into the table without ever
//! letting it overwrite the second.

use super::McpManager;
use super::connections::{Connection, Slot};
use crate::config::{CallScope, McpServer, McpServerId, McpTransport};
use crate::error::{McpError, McpResult};
use crate::model_view::{TokenCaps, model_tool_view};
use crate::namespace::assign_exposed_name;
use crate::policy::{ApprovalState, ServerHints, ToolPolicy, ToolPolicyPatch};
use crate::protocol::types::RejectedTool;
use crate::sanitize::{sanitize_line, sanitize_schema, sanitize_text};
use crate::store::StoredTool;
use aai_gateway::types::ToolSpec;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// What one reconciliation of a server's tool list found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolSyncReport {
    /// Newly discovered tools (disabled, pending review).
    pub added: Vec<String>,
    /// Approved tools whose definition changed; they are blocked until re-approved.
    pub changed: Vec<String>,
    /// Tools the server no longer offers.
    pub removed: Vec<String>,
    /// Entries the client refused, with reasons.
    pub rejected: Vec<RejectedTool>,
}

/// A tool with its review state, for display.
///
/// `title`, `description`, `input_schema` and `hints` come from the server.
/// They are sanitised and length-limited here but remain **untrusted**: show
/// them as the server's claims, never as facts about what the tool does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub server_id: McpServerId,
    pub server_name: String,
    pub server_slug: String,
    /// The server's own tool name.
    pub name: String,
    /// The name models and callers use: `mcp.<slug>.<tool>`.
    pub exposed_name: String,
    /// Always true: the descriptive fields are server-supplied.
    pub untrusted: bool,
    pub title: Option<String>,
    pub description: String,
    pub input_schema: Value,
    /// The server's own claims about the tool. Never used for decisions.
    pub hints: ServerHints,
    pub policy: ToolPolicy,
    pub approval: ApprovalState,
    /// Hash of the current definition; pass it to `approve_tool`.
    pub definition_hash: String,
    /// The description the user approved, when the definition has changed since.
    pub approved_description: Option<String>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    pub changed_at: Option<DateTime<Utc>>,
    /// Still advertised by the server.
    pub present: bool,
    /// Enabled, approved and present: the tool can be called (subject to scope and launch approval).
    pub usable: bool,
}

fn usable(tool: &StoredTool) -> bool {
    tool.present && tool.policy.enabled && tool.approval_state() == ApprovalState::Approved
}

fn tool_info(server: &McpServer, tool: &StoredTool) -> McpToolInfo {
    let limit = server.trust.description_limit();
    let approval = tool.approval_state();
    let approved_description = (approval == ApprovalState::DefinitionChanged)
        .then(|| {
            tool.approved_definition
                .as_ref()
                .and_then(|d| d.get("description"))
                .and_then(Value::as_str)
                .map(|d| sanitize_text(d, limit))
        })
        .flatten();
    McpToolInfo {
        server_id: server.id,
        server_name: server.name.clone(),
        server_slug: server.slug.clone(),
        name: sanitize_line(&tool.name, 128),
        exposed_name: tool.exposed_name.clone(),
        untrusted: true,
        title: tool.title.as_deref().map(|t| sanitize_line(t, 120)),
        description: sanitize_text(&tool.description, limit),
        input_schema: sanitize_schema(&tool.input_schema),
        hints: ServerHints::from_annotations(tool.annotations.as_ref()),
        policy: tool.policy,
        approval,
        definition_hash: tool.definition_hash.clone(),
        approved_description,
        approved_by: tool.approved_by.clone(),
        approved_at: tool.approved_at,
        changed_at: tool.changed_at,
        present: tool.present,
        usable: usable(tool),
    }
}

impl McpManager {
    /// Reconcile the server's advertised tools with the tool table.
    pub(crate) async fn sync_tools_on(
        &self,
        server: &McpServer,
        slot: &Slot,
        conn: &Connection,
    ) -> McpResult<ToolSyncReport> {
        let _sync = slot.sync.lock().await;
        let listing = conn.client.list_tools().await?;
        let store = &self.inner.store;
        let existing: HashMap<String, StoredTool> = store
            .tools_of(server.id)
            .await?
            .into_iter()
            .map(|t| (t.name.clone(), t))
            .collect();
        let mut taken: HashSet<String> = store.exposed_names().await?.into_iter().collect();
        let reserved: HashSet<String> = self
            .inner
            .config
            .reserved_tool_names
            .iter()
            .map(|n| n.to_ascii_lowercase())
            .collect();
        let now = aai_core::now();
        let mut report = ToolSyncReport {
            rejected: listing.rejected.clone(),
            ..ToolSyncReport::default()
        };
        let mut seen: HashSet<&str> = HashSet::new();

        for definition in &listing.tools {
            seen.insert(definition.name.as_str());
            let hash = definition.definition_hash();
            match existing.get(&definition.name) {
                None => {
                    let exposed_name =
                        assign_exposed_name(&server.slug, &definition.name, &taken, &reserved);
                    taken.insert(exposed_name.to_ascii_lowercase());
                    store
                        .insert_tool(&StoredTool {
                            server_id: server.id,
                            name: definition.name.clone(),
                            exposed_name,
                            title: definition.title.clone(),
                            description: definition.description.clone(),
                            input_schema: definition.input_schema.clone(),
                            output_schema: definition.output_schema.clone(),
                            annotations: definition.annotations.clone(),
                            definition_hash: hash,
                            approved_hash: None,
                            approved_definition: None,
                            approved_by: None,
                            approved_at: None,
                            // Always disabled, whatever the server's defaults or the server itself say.
                            policy: ToolPolicy::for_new_tool(server.tool_defaults),
                            present: true,
                            first_seen_at: now,
                            last_seen_at: now,
                            changed_at: None,
                        })
                        .await?;
                    report.added.push(definition.name.clone());
                }
                Some(known) => {
                    // A reviewed tool whose definition is no longer the approved one: possible rug pull.
                    let diverged = known
                        .approved_hash
                        .as_ref()
                        .is_some_and(|approved| *approved != hash);
                    let newly_changed = known.definition_hash != hash;
                    store
                        .update_tool_definition(
                            server.id,
                            definition,
                            &hash,
                            (diverged && newly_changed).then_some(now),
                        )
                        .await?;
                    if diverged && newly_changed {
                        report.changed.push(definition.name.clone());
                        let limit = 300;
                        let before = known
                            .approved_definition
                            .as_ref()
                            .and_then(|d| d.get("description"))
                            .and_then(Value::as_str)
                            .unwrap_or(&known.description);
                        self.inner
                            .record(
                                server.id,
                                "tool_definition_changed",
                                format!("MCP server {} changed the definition of tool {} after it was approved; the tool is blocked until reviewed again", server.name, known.exposed_name),
                                json!({
                                    "tool": known.exposed_name,
                                    "approved_hash": known.approved_hash,
                                    "new_hash": hash,
                                    "approved_description": sanitize_text(before, limit),
                                    "new_description": sanitize_text(&definition.description, limit),
                                }),
                            )
                            .await;
                    }
                }
            }
        }
        for (name, known) in &existing {
            if known.present && !seen.contains(name.as_str()) {
                store.set_tool_present(server.id, name, false).await?;
                report.removed.push(name.clone());
            }
        }
        report.added.sort();
        report.changed.sort();
        report.removed.sort();
        if !report.added.is_empty() {
            self.inner
                .record(
                    server.id,
                    "tools_discovered",
                    format!("MCP server {} offers {} new tool(s) awaiting review", server.name, report.added.len()),
                    json!({"count": report.added.len(), "tools": report.added.iter().take(50).map(|n| sanitize_line(n, 128)).collect::<Vec<_>>()}),
                )
                .await;
        }
        if !(report.added.is_empty() && report.changed.is_empty() && report.removed.is_empty()) {
            self.invalidate_stale_workforce(server).await?;
        }
        for rejected in &report.rejected {
            tracing::warn!(server = %server.name, tool = %rejected.name, reason = %rejected.reason, "ignored an MCP tool definition");
        }
        let ttl = listing
            .ttl_ms
            .map(Duration::from_millis)
            .map_or(self.inner.config.tool_list_ttl, |ttl| {
                ttl.clamp(Duration::from_secs(1), Duration::from_secs(3600))
            });
        let mut state = slot.state.lock();
        state.tools_synced_at = Some(Instant::now());
        state.tools_ttl = ttl;
        state.last_sync = Some(report.clone());
        Ok(report)
    }

    /// Fetch the server's tool list now (connecting if needed) and reconcile it.
    pub async fn refresh_tools(&self, id: McpServerId) -> McpResult<ToolSyncReport> {
        let server = self.get_server(id).await?;
        let slot = self.inner.slot(id);
        let was_connected = slot
            .conn
            .lock()
            .await
            .as_ref()
            .is_some_and(|c| !c.client.is_closed());
        let conn = self.ensure_connected(&server).await?;
        if !was_connected {
            // Connecting has just synced; report what that found.
            if let Some(report) = slot.state.lock().last_sync.clone() {
                return Ok(report);
            }
        }
        self.sync_tools_on(&server, &slot, &conn).await
    }

    /// Refresh before use when the cached list is older than its time-to-live.
    pub(crate) async fn refresh_if_stale(
        &self,
        server: &McpServer,
        slot: &Slot,
        conn: &Connection,
    ) -> McpResult<()> {
        let stale = {
            let state = slot.state.lock();
            state
                .tools_synced_at
                .is_none_or(|at| at.elapsed() >= state.tools_ttl)
        };
        if stale {
            self.sync_tools_on(server, slot, conn).await?;
        }
        Ok(())
    }

    /// Every known tool with its policy and review state, optionally for one
    /// server. Reads the table only; it does not start any server.
    pub async fn list_tools(&self, server: Option<McpServerId>) -> McpResult<Vec<McpToolInfo>> {
        let servers: HashMap<McpServerId, McpServer> = self
            .list_servers()
            .await?
            .into_iter()
            .map(|s| (s.id, s))
            .collect();
        let tools = match server {
            Some(id) => {
                if !servers.contains_key(&id) {
                    return Err(McpError::not_found("mcp server", id));
                }
                self.inner.store.tools_of(id).await?
            }
            None => self.inner.store.all_tools().await?,
        };
        Ok(tools
            .iter()
            .filter_map(|tool| {
                servers
                    .get(&tool.server_id)
                    .map(|server| tool_info(server, tool))
            })
            .collect())
    }

    /// Find a tool of `server` by the server's own name for it or by its
    /// exposed `mcp.<slug>.<tool>` name. The exposed name is the one to use
    /// from a user interface: the server's own name is shown sanitised, so
    /// what the user sees is not always what the server sent.
    async fn stored_tool(&self, server: McpServerId, name: &str) -> McpResult<StoredTool> {
        if let Some(tool) = self.inner.store.tool(server, name).await? {
            return Ok(tool);
        }
        match self.inner.store.tool_by_exposed_name(name).await? {
            Some(tool) if tool.server_id == server => Ok(tool),
            _ => Err(McpError::not_found("mcp tool", sanitize_line(name, 200))),
        }
    }

    /// Record that the user reviewed and approved a tool's current definition.
    ///
    /// `definition_hash` must be the hash the user was shown
    /// ([`McpToolInfo::definition_hash`]): if the server changed the tool in
    /// the meantime the approval is refused rather than applied to text the
    /// user never saw. Approving does not enable the tool; see
    /// [`McpManager::set_tool_policy`].
    ///
    /// `name` is the tool's exposed name or the server's own name for it.
    pub async fn approve_tool(
        &self,
        server: McpServerId,
        name: &str,
        definition_hash: &str,
        approved_by: &str,
    ) -> McpResult<McpToolInfo> {
        let owner = self.get_server(server).await?;
        let tool = self.stored_tool(server, name).await?;
        let name = tool.name.as_str();
        if tool.definition_hash != definition_hash {
            return Err(McpError::Conflict(format!(
                "tool {} changed since it was shown; review it again",
                tool.exposed_name
            )));
        }
        let snapshot =
            serde_json::to_value(tool.definition()).map_err(aai_storage::StorageError::from)?;
        self.inner
            .store
            .approve_tool(server, name, definition_hash, &snapshot, approved_by)
            .await?;
        self.inner
            .record(
                server,
                "tool_approved",
                format!("Tool {} approved by {approved_by}", tool.exposed_name),
                json!({"tool": tool.exposed_name, "definition_hash": definition_hash, "approved_by": approved_by}),
            )
            .await;
        Ok(tool_info(&owner, &self.stored_tool(server, name).await?))
    }

    /// Change the user's policy for a tool. A tool can only be enabled once
    /// its current definition is approved.
    pub async fn set_tool_policy(
        &self,
        server: McpServerId,
        name: &str,
        patch: ToolPolicyPatch,
    ) -> McpResult<McpToolInfo> {
        let owner = self.get_server(server).await?;
        let tool = self.stored_tool(server, name).await?;
        let name = tool.name.as_str();
        let mut policy = tool.policy;
        if let Some(risk) = patch.risk {
            policy.risk = risk;
        }
        if let Some(side_effect) = patch.side_effect {
            policy.side_effect = side_effect;
        }
        if let Some(requires_approval) = patch.requires_approval {
            policy.requires_approval = requires_approval;
        }
        if let Some(enabled) = patch.enabled {
            if enabled && !policy.enabled {
                match tool.approval_state() {
                    ApprovalState::Approved => {}
                    ApprovalState::PendingReview => {
                        return Err(McpError::ToolNotApproved(tool.exposed_name));
                    }
                    ApprovalState::DefinitionChanged => {
                        return Err(McpError::ToolDefinitionChanged(tool.exposed_name));
                    }
                }
            }
            policy.enabled = enabled;
        }
        self.inner
            .store
            .set_tool_policy(server, name, &policy)
            .await?;
        self.inner
            .record(
                server,
                "tool_policy_changed",
                format!("Policy of tool {} changed", tool.exposed_name),
                json!({"tool": tool.exposed_name, "policy": policy}),
            )
            .await;
        Ok(tool_info(&owner, &self.stored_tool(server, name).await?))
    }

    pub async fn disable_tool(&self, server: McpServerId, name: &str) -> McpResult<McpToolInfo> {
        self.set_tool_policy(
            server,
            name,
            ToolPolicyPatch {
                enabled: Some(false),
                ..ToolPolicyPatch::default()
            },
        )
        .await
    }

    /// The tools a caller may be offered: enabled, approved, still present, on
    /// an enabled server whose scope includes the caller (and, for local
    /// servers, whose launch is approved). Descriptions and schemas are the
    /// compact model view ([`crate::model_view`]): sanitised, capped and
    /// prefixed with their provenance. Sorted by name, so the
    /// list is stable for prompt caching. Does not start any server.
    pub async fn tool_specs_for(&self, scope: &CallScope) -> McpResult<Vec<ToolSpec>> {
        let mut specs = Vec::new();
        for server in self.list_servers().await? {
            if !server.enabled || !server.scope.permits(scope) {
                continue;
            }
            if matches!(server.transport, McpTransport::Stdio(_))
                && !self.inner.launch_status(&server).await?.approved
            {
                continue;
            }
            for tool in self.inner.store.tools_of(server.id).await? {
                if !usable(&tool) {
                    continue;
                }
                let view = model_tool_view(
                    &server.name,
                    &tool.description,
                    server.trust.description_limit(),
                    &tool.input_schema,
                    &self.token_caps_for(&server.slug),
                );
                specs.push(ToolSpec {
                    name: tool.exposed_name.clone(),
                    description: view.description,
                    input_schema: view.input_schema,
                });
            }
        }
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(specs)
    }

    /// The caps on what models are shown of `slug`'s tools and results.
    pub fn token_caps_for(&self, slug: &str) -> TokenCaps {
        self.inner.config.token_settings.for_server(slug)
    }

    /// The full (sanitised, uncapped) definition of one tool, for a model that
    /// was offered only its compact view: what `mcp.describe_tool` returns.
    /// Refused unless the caller could be offered the tool by
    /// [`McpManager::tool_specs_for`]. Does not start any server.
    pub async fn describe_tool(
        &self,
        scope: &CallScope,
        exposed_name: &str,
    ) -> McpResult<McpToolInfo> {
        let not_found = || McpError::not_found("mcp tool", sanitize_line(exposed_name, 200));
        let tool = self
            .inner
            .store
            .tool_by_exposed_name(exposed_name)
            .await?
            .ok_or_else(not_found)?;
        let server = self.get_server(tool.server_id).await?;
        if !server.enabled || !server.scope.permits(scope) || !usable(&tool) {
            return Err(not_found());
        }
        if matches!(server.transport, McpTransport::Stdio(_))
            && !self.inner.launch_status(&server).await?.approved
        {
            return Err(not_found());
        }
        Ok(tool_info(&server, &tool))
    }
}
