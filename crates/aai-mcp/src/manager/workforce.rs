//! Letting AI employees use a server's tools.
//!
//! Approving and enabling a tool (see `tools.rs`) makes it callable from the
//! application. Handing a server's tools to autonomous employees is a second,
//! separate decision by the owner, recorded here and bound to the server's
//! whole advertised tool list:
//!
//! * the list is summarised by a hash over every present tool's name and
//!   definition hash, so a tool added, removed or changed by the server gives
//!   a different hash;
//! * an approval names the hash the owner was shown; a different current
//!   hash refuses the approval;
//! * when a refresh finds a different list, the approval is deleted and
//!   logged (`workforce_approval_invalidated`); changing the list back does
//!   not restore it;
//! * servers left at [`TrustLevel::Untrusted`] cannot be approved: the owner
//!   has to say they trust the server at least to the `Standard` level first;
//! * the owner may set a risk level for individual tools at approval time;
//!   that is the only way a tool's risk for employees can go below what the
//!   adapter derives on its own (see `aai-workforce`).
//!
//! Calls made with [`crate::CallRequest::for_workforce`] are refused unless
//! all of this holds at the moment of the call.

use super::McpManager;
use crate::config::{AccessScope, McpServer, McpServerId, McpTransport, TrustLevel};
use crate::error::{McpError, McpResult};
use crate::hash::hash_json;
use crate::policy::{ApprovalState, ServerHints, ToolPolicy};
use crate::sanitize::{sanitize_line, sanitize_schema, sanitize_text};
use crate::store::StoredTool;
use aai_core::RiskLevel;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// The owner's approval of a server's tool list for AI employees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkforceApproval {
    /// [`WorkforceServer::tool_list_hash`] at the time of approval.
    pub tool_list_hash: String,
    /// Risk levels the owner chose for individual tools, by exposed name.
    pub risk_overrides: BTreeMap<String, RiskLevel>,
    pub approved_by: String,
    pub approved_at: DateTime<Utc>,
}

/// Where a server stands with respect to employee use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkforceState {
    /// Never approved for employees, or the approval was withdrawn or invalidated.
    NotApproved,
    /// Approved, but the server's tool list is no longer the approved one.
    ToolListChanged,
    /// The current tool list is the approved one.
    Approved,
}

/// One tool of a server, as the workforce adapter sees it.
///
/// `title`, `description`, `input_schema` and `hints` are server-supplied:
/// sanitised and length-limited, still untrusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkforceTool {
    /// The server's own tool name (sanitised for display).
    pub name: String,
    /// `mcp.<slug>.<tool>`.
    pub exposed_name: String,
    pub title: Option<String>,
    pub description: String,
    pub input_schema: Value,
    /// The server's claims about the tool. Untrusted.
    pub hints: ServerHints,
    /// The owner's policy for the tool.
    pub policy: ToolPolicy,
    /// Present, enabled and its current definition approved.
    pub usable: bool,
    /// The risk the owner set for employees at workforce approval, if any.
    pub risk_override: Option<RiskLevel>,
    pub definition_hash: String,
}

impl WorkforceTool {
    /// The compact view to offer a model (capped description with a short
    /// provenance prefix, squeezed schema). `caps` from
    /// [`McpManager::token_caps_for`]. The full definition stays in `self`.
    pub fn model_view(
        &self,
        server: &WorkforceServer,
        caps: &crate::model_view::TokenCaps,
    ) -> crate::model_view::ModelToolView {
        crate::model_view::model_tool_view(
            &server.name,
            &self.description,
            server.trust.description_limit(),
            &self.input_schema,
            caps,
        )
    }
}

/// A server and everything that decides whether employees may use its tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkforceServer {
    pub server_id: McpServerId,
    pub name: String,
    pub slug: String,
    pub enabled: bool,
    pub trust: TrustLevel,
    pub scope: AccessScope,
    /// A remote (HTTP) server rather than a local program.
    pub remote: bool,
    /// True for remote servers; for local ones, whether the current launch spec is approved.
    pub launch_approved: bool,
    /// Hash of the current advertised tool list; pass it to [`McpManager::approve_for_workforce`].
    pub tool_list_hash: String,
    pub approval: Option<WorkforceApproval>,
    pub state: WorkforceState,
    /// Why employees cannot use the server right now; empty when they can.
    pub blockers: Vec<String>,
    /// Every tool the server currently advertises, sorted by exposed name.
    pub tools: Vec<WorkforceTool>,
}

impl WorkforceServer {
    /// Employees may be given this server's usable tools.
    pub fn exposable(&self) -> bool {
        self.blockers.is_empty()
    }
}

/// Hash over the present tools' names and definition hashes, in name order.
fn tool_list_hash(tools: &[StoredTool]) -> String {
    let mut entries: Vec<(&str, &str)> = tools
        .iter()
        .filter(|t| t.present)
        .map(|t| (t.name.as_str(), t.definition_hash.as_str()))
        .collect();
    entries.sort();
    hash_json(&json!(entries))
}

fn usable(tool: &StoredTool) -> bool {
    tool.present && tool.policy.enabled && tool.approval_state() == ApprovalState::Approved
}

impl McpManager {
    /// Default hard limit of one tool call.
    pub fn call_timeout(&self) -> Duration {
        self.inner.config.call_timeout
    }

    /// The server's standing for employee use, with its tools. Reads the
    /// database only; it does not start the server.
    pub async fn workforce_server(&self, id: McpServerId) -> McpResult<WorkforceServer> {
        let server = self.get_server(id).await?;
        self.workforce_view(&server).await
    }

    /// [`McpManager::workforce_server`] for every configured server.
    pub async fn workforce_servers(&self) -> McpResult<Vec<WorkforceServer>> {
        let mut out = Vec::new();
        for server in self.list_servers().await? {
            out.push(self.workforce_view(&server).await?);
        }
        Ok(out)
    }

    async fn workforce_view(&self, server: &McpServer) -> McpResult<WorkforceServer> {
        let stored = self.inner.store.tools_of(server.id).await?;
        let hash = tool_list_hash(&stored);
        let approval = self.inner.store.workforce_approval(server.id).await?;
        let launch_approved = match server.transport {
            McpTransport::Stdio(_) => self.inner.launch_status(server).await?.approved,
            McpTransport::Http(_) => true,
        };
        let state = match &approval {
            None => WorkforceState::NotApproved,
            Some(a) if a.tool_list_hash == hash => WorkforceState::Approved,
            Some(_) => WorkforceState::ToolListChanged,
        };
        let mut blockers = Vec::new();
        if !server.enabled {
            blockers.push("the server is disabled".to_string());
        }
        if server.trust == TrustLevel::Untrusted {
            blockers.push("the server is marked untrusted".to_string());
        }
        if !launch_approved {
            blockers.push("its launch command is not approved".to_string());
        }
        match state {
            WorkforceState::NotApproved => {
                blockers.push("its tool list is not approved for employees".to_string())
            }
            WorkforceState::ToolListChanged => blockers
                .push("its tool list changed since it was approved for employees".to_string()),
            WorkforceState::Approved => {}
        }
        let limit = server.trust.description_limit();
        let mut tools: Vec<WorkforceTool> = stored
            .iter()
            .filter(|t| t.present)
            .map(|t| WorkforceTool {
                name: sanitize_line(&t.name, 128),
                exposed_name: t.exposed_name.clone(),
                title: t.title.as_deref().map(|x| sanitize_line(x, 120)),
                description: sanitize_text(&t.description, limit),
                input_schema: sanitize_schema(&t.input_schema),
                hints: ServerHints::from_annotations(t.annotations.as_ref()),
                policy: t.policy,
                usable: usable(t),
                risk_override: approval
                    .as_ref()
                    .and_then(|a| a.risk_overrides.get(&t.exposed_name).copied()),
                definition_hash: t.definition_hash.clone(),
            })
            .collect();
        tools.sort_by(|a, b| a.exposed_name.cmp(&b.exposed_name));
        Ok(WorkforceServer {
            server_id: server.id,
            name: server.name.clone(),
            slug: server.slug.clone(),
            enabled: server.enabled,
            trust: server.trust,
            scope: server.scope.clone(),
            remote: matches!(server.transport, McpTransport::Http(_)),
            launch_approved,
            tool_list_hash: hash,
            approval,
            state,
            blockers,
            tools,
        })
    }

    /// Record the owner's approval to let employees use this server's tools.
    ///
    /// `tool_list_hash` must be the hash the owner was shown
    /// ([`WorkforceServer::tool_list_hash`]). `risk_overrides` sets the risk
    /// of individual tools (by exposed name) for employees; tools without an
    /// entry get the adapter's conservative default. Approving does not
    /// enable or approve any individual tool, and grants nothing to anyone:
    /// employees still need the `mcp.<slug>` grant.
    pub async fn approve_for_workforce(
        &self,
        id: McpServerId,
        tool_list_hash: &str,
        risk_overrides: BTreeMap<String, RiskLevel>,
        approved_by: &str,
    ) -> McpResult<WorkforceServer> {
        let server = self.get_server(id).await?;
        if server.trust == TrustLevel::Untrusted {
            return Err(McpError::Invalid(format!(
                "MCP server {} is marked untrusted; raise its trust level after verifying it before approving it for employees",
                server.name
            )));
        }
        let view = self.workforce_view(&server).await?;
        if view.tool_list_hash != tool_list_hash {
            return Err(McpError::Conflict(format!(
                "the tools of MCP server {} changed since they were shown; review them again",
                server.name
            )));
        }
        if let Some(unknown) = risk_overrides
            .keys()
            .find(|name| !view.tools.iter().any(|t| &t.exposed_name == *name))
        {
            return Err(McpError::Invalid(format!(
                "{} is not a tool of MCP server {}",
                sanitize_line(unknown, 200),
                server.name
            )));
        }
        let approval = WorkforceApproval {
            tool_list_hash: tool_list_hash.to_string(),
            risk_overrides,
            approved_by: approved_by.to_string(),
            approved_at: aai_core::now(),
        };
        self.inner
            .store
            .set_workforce_approval(id, &approval)
            .await?;
        self.inner
            .record(
                id,
                "workforce_approved",
                format!("Tools of MCP server {} approved for AI employees by {approved_by}", server.name),
                json!({"tool_list_hash": tool_list_hash, "risk_overrides": approval.risk_overrides, "approved_by": approved_by}),
            )
            .await;
        self.workforce_view(&server).await
    }

    /// Withdraw the approval; employees can no longer use the server's tools.
    pub async fn revoke_workforce(&self, id: McpServerId) -> McpResult<()> {
        let server = self.get_server(id).await?;
        if self.inner.store.clear_workforce_approval(id).await? {
            self.inner
                .record(
                    id,
                    "workforce_revoked",
                    format!(
                        "Use of MCP server {} by AI employees withdrawn",
                        server.name
                    ),
                    json!({}),
                )
                .await;
        }
        Ok(())
    }

    /// Refuse unless employees may use `server` in its current form.
    pub(crate) async fn check_workforce(&self, server: &McpServer) -> McpResult<()> {
        let view = self.workforce_view(server).await?;
        if view.exposable() {
            Ok(())
        } else {
            Err(McpError::WorkforceNotApproved(server.name.clone()))
        }
    }

    /// After a tool-list refresh: delete an approval whose list is no longer
    /// the server's, so that reverting the list does not restore it.
    pub(crate) async fn invalidate_stale_workforce(&self, server: &McpServer) -> McpResult<()> {
        let Some(approval) = self.inner.store.workforce_approval(server.id).await? else {
            return Ok(());
        };
        let current = tool_list_hash(&self.inner.store.tools_of(server.id).await?);
        if approval.tool_list_hash == current {
            return Ok(());
        }
        self.inner.store.clear_workforce_approval(server.id).await?;
        self.inner
            .record(
                server.id,
                "workforce_approval_invalidated",
                format!(
                    "MCP server {} changed its tools after they were approved for AI employees; its tools are unavailable to employees until approved again",
                    server.name
                ),
                json!({"approved_hash": approval.tool_list_hash, "new_hash": current}),
            )
            .await;
        Ok(())
    }
}
