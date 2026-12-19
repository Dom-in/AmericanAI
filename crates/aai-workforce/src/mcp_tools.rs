//! Tools from external MCP servers, for employees, through the tool registry.
//!
//! Every tool of an MCP server the owner approved for employees is registered
//! as one registry tool, so it passes the same gatekeeper as the built-in
//! tools (permission, schema, approval policy, emergency stop, audit):
//!
//! * **Only approved servers.** A server's tools are registered only when the
//!   server is enabled, not marked untrusted, its launch command (local
//!   servers) is approved, and the owner approved its current tool list for
//!   employees ([`aai_mcp::McpManager::approve_for_workforce`]). Of those,
//!   only tools the owner reviewed and enabled are registered.
//! * **Ids and permission.** Tool id `mcp.<server>.<tool>` (lowercased, other
//!   characters as `_`), permission `mcp.<server>` - granted only to
//!   employees whose organisation grants name it exactly (see
//!   [`crate::permissions_for`]). There is no baseline or wildcard grant.
//! * **Risk.** High unless the owner set a risk for the tool when approving
//!   the server for employees. The server's own read-only claim can lower it
//!   to Medium, never further, and only when the owner's MCP policy for the
//!   tool already says Medium or lower without per-call approval, on a server
//!   not marked untrusted. Critical in the owner's MCP policy stays Critical.
//! * **Per-call approval.** When the owner's MCP policy for a tool requires
//!   an approval for every call (the default for new tools; also always for
//!   Critical tools and untrusted servers, see [`mcp_tool_requires_approval`]),
//!   each call is held for a person whatever the company's approval policy
//!   says, even under `AllowWithinLimits` and whatever risk the owner set at
//!   workforce approval ([`aai_tools::Tool::requires_approval`]). The
//!   requirement is read when the tool is registered and again whenever the
//!   server's standing is refreshed; either one demanding approval holds the call.
//! * **Changes.** When the server's tool list changes after approval, the
//!   approval is invalidated by `aai-mcp`; the tools are refused (and, with
//!   [`McpToolset`] installed as an offer filter on [`crate::RegistryTools`],
//!   no longer offered) until the owner approves the new list. A tool whose
//!   definition differs from the one registered is refused until the
//!   registry is rebuilt.
//! * **Calls.** Made through `McpManager` on behalf of the run's employee
//!   (its scope and audit), with the gatekeeper's decision as the approval,
//!   bounded by a timeout below the registry's, cancelled when the run is
//!   cancelled or the emergency stop is engaged. Results are fenced as
//!   untrusted data; server errors are classified.
//!
//! * **Size.** Models see the compact view from `aai_mcp::model_view`: a
//!   short unverified-text prefix, a capped description and a schema trimmed
//!   to the server's [`aai_mcp::TokenCaps`] (withheld when it cannot fit).
//!   The built-in `mcp.describe_tool` returns a tool's full definition, and
//!   in [`McpToolset::on_demand`] mode `mcp.load_tools` lets a run load a
//!   server's tools only when its task needs them (see `builtin`).
//!
//! Tools are registered when the registry is built. A server approved, or a
//! tool enabled, after that becomes available at the next registry build
//! (application start).

mod builtin;

pub use builtin::LOAD_TOOLS;

use crate::tools::ToolOffer;
use aai_core::RiskLevel;
use aai_mcp::{
    AccessScope, CallScope, McpError, McpManager, McpServerId, TrustLevel, WorkforceServer,
    WorkforceTool,
};
use aai_runtime::Run;
use aai_tools::{PermissionSet, ToolDescriptor, ToolError, ToolRegistry};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::Duration;

mod registry_tool;
mod schema;

use registry_tool::McpRegistryTool;
pub use schema::registry_schema;

/// First segment of every MCP permission and tool id.
pub const MCP_PREFIX: &str = "mcp";

/// Added to the MCP call timeout for the registry's own (outer) bound, so the
/// MCP client times out first and its audit row is written.
const REGISTRY_TIMEOUT_MARGIN: Duration = Duration::from_secs(5);

/// How often a running call checks the emergency stop.
const STOP_POLL: Duration = Duration::from_millis(100);

/// The permission that gates every tool of the server with this slug.
pub fn mcp_permission(server_slug: &str) -> String {
    format!("{MCP_PREFIX}.{server_slug}")
}

/// The registry id of an MCP tool's exposed name (`mcp.<slug>.<tool>`):
/// lowercased, characters outside `[a-z0-9_.]` replaced by `_`. `None` when
/// the result would not be a valid registry id (over 64 characters).
pub fn mcp_tool_id(exposed_name: &str) -> Option<String> {
    let id: String = exposed_name
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ok = id.len() <= 64 && id.starts_with("mcp.") && !id.ends_with('.') && !id.contains("..");
    ok.then_some(id)
}

/// The risk an employee's call of `tool` is assessed at. See the module documentation.
pub fn mcp_tool_risk(trust: TrustLevel, tool: &WorkforceTool) -> RiskLevel {
    if let Some(owner) = tool.risk_override {
        return owner;
    }
    if tool.policy.risk == RiskLevel::Critical {
        return RiskLevel::Critical;
    }
    let claims_read_only =
        tool.hints.read_only == Some(true) && tool.hints.destructive != Some(true);
    let derived =
        if claims_read_only && trust != TrustLevel::Untrusted && !tool.policy.requires_approval {
            RiskLevel::Medium
        } else {
            RiskLevel::High
        };
    derived.max(tool.policy.risk).max(RiskLevel::Medium)
}

/// Whether every call of `tool` must be approved by a person, whatever the
/// company's approval policy: the owner's MCP policy for the tool says so,
/// the tool is Critical in it, or the server is marked untrusted (mirrors
/// the rule `aai-mcp` applies to the owner's own calls).
pub fn mcp_tool_requires_approval(trust: TrustLevel, tool: &WorkforceTool) -> bool {
    tool.policy.requires_approval
        || tool.policy.risk == RiskLevel::Critical
        || trust == TrustLevel::Untrusted
}

/// Whether one server's tools may be offered and called right now, as last seen.
#[derive(Debug, Clone)]
struct Gate {
    open: bool,
    name: String,
    scope: AccessScope,
    /// Exposed names of the tools whose every call needs a person's approval.
    approval_required: HashSet<String>,
}

struct Shared {
    manager: McpManager,
    gates: RwLock<HashMap<McpServerId, Gate>>,
    /// Registry id -> server, for the tools registered by this toolset.
    tools: RwLock<HashMap<String, McpServerId>>,
    /// The built-in MCP tools (`mcp.describe_tool`, `mcp.load_tools`) and
    /// what they need to know about the registered tools.
    builtin: builtin::BuiltinState,
}

/// The MCP tools of the registry, and their current availability.
///
/// Clone it freely; clones share state. Install it on
/// [`crate::RegistryTools::with_offer_filter`] so closed servers' tools are
/// not offered to models, and call [`McpToolset::refresh`] when MCP settings
/// change (events with `payload.source == "mcp"`).
#[derive(Clone)]
pub struct McpToolset {
    shared: Arc<Shared>,
}

/// A tool that was not registered, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedMcpTool {
    pub exposed_name: String,
    pub reason: String,
}

/// What [`McpToolset::register`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpRegistration {
    /// Registry ids registered, sorted.
    pub registered: Vec<String>,
    /// Usable tools of approved servers that could not be registered.
    pub skipped: Vec<SkippedMcpTool>,
    /// Servers whose tools were not registered, with the reasons.
    pub servers_withheld: Vec<(String, Vec<String>)>,
    /// Built-in MCP tools registered alongside (`mcp.describe_tool`, and
    /// `mcp.load_tools` in on-demand mode); none when no MCP tool was.
    pub builtin: Vec<String>,
}

fn tool_error(error: McpError) -> ToolError {
    match error {
        McpError::Storage(inner) => ToolError::Storage(inner),
        other => ToolError::Execution(format!(
            "MCP: {}",
            aai_mcp::sanitize::sanitize_line(&other.to_string(), 500)
        )),
    }
}

impl McpToolset {
    pub fn new(manager: McpManager) -> Self {
        Self {
            shared: Arc::new(Shared {
                manager,
                gates: RwLock::new(HashMap::new()),
                tools: RwLock::new(HashMap::new()),
                builtin: builtin::BuiltinState::default(),
            }),
        }
    }

    /// Offer a server's tools to a run only after the run asked for them
    /// with `mcp.load_tools` (one line per server until then). Set before
    /// [`Self::register`]; off by default.
    pub fn on_demand(self) -> Self {
        self.shared.builtin.set_on_demand(true);
        self
    }

    pub fn manager(&self) -> &McpManager {
        &self.shared.manager
    }

    /// Register the usable tools of every server approved for employees.
    /// Reads the database only; no server is started.
    pub async fn register(
        &self,
        registry: &mut ToolRegistry,
    ) -> Result<McpRegistration, ToolError> {
        let servers = self
            .shared
            .manager
            .workforce_servers()
            .await
            .map_err(tool_error)?;
        let mut report = McpRegistration::default();
        let timeout = self.shared.manager.call_timeout() + REGISTRY_TIMEOUT_MARGIN;
        for server in &servers {
            self.set_gate(server);
            if !server.exposable() {
                report
                    .servers_withheld
                    .push((server.name.clone(), server.blockers.clone()));
                continue;
            }
            for tool in server.tools.iter().filter(|t| t.usable) {
                let Some(id) = mcp_tool_id(&tool.exposed_name) else {
                    report.skipped.push(SkippedMcpTool {
                        exposed_name: tool.exposed_name.clone(),
                        reason: "the name is too long for a registry tool id".into(),
                    });
                    continue;
                };
                let caps = self.shared.manager.token_caps_for(&server.slug);
                let adapter =
                    McpRegistryTool::new(self.clone(), server, tool, id.clone(), timeout, &caps);
                match registry.register(adapter) {
                    Ok(()) => {
                        self.shared
                            .tools
                            .write()
                            .map_err(|_| {
                                ToolError::Execution("MCP tool table lock poisoned".into())
                            })?
                            .insert(id.clone(), server.server_id);
                        self.shared.builtin.add(server, tool, &id)?;
                        report.registered.push(id);
                    }
                    Err(ToolError::Registration(reason)) => report.skipped.push(SkippedMcpTool {
                        exposed_name: tool.exposed_name.clone(),
                        reason,
                    }),
                    Err(other) => return Err(other),
                }
            }
        }
        report.registered.sort();
        if !report.registered.is_empty() {
            report.builtin = builtin::register(self, registry, &mut report.skipped)?;
        }
        Ok(report)
    }

    /// Re-read every server's standing; tools of servers that are no longer
    /// approved for employees stop being offered and are refused.
    pub async fn refresh(&self) -> Result<(), ToolError> {
        for server in self
            .shared
            .manager
            .workforce_servers()
            .await
            .map_err(tool_error)?
        {
            self.set_gate(&server);
        }
        Ok(())
    }

    fn set_gate(&self, server: &WorkforceServer) {
        // A poisoned lock fails closed: `gate` then answers `None`, so every
        // MCP tool reads as closed. The skipped update is logged, not hidden.
        let Ok(mut gates) = self.shared.gates.write() else {
            tracing::error!(server = %server.server_id, "MCP gate lock poisoned; tools stay closed");
            return;
        };
        gates.insert(
            server.server_id,
            Gate {
                open: server.exposable(),
                name: server.name.clone(),
                scope: server.scope.clone(),
                approval_required: server
                    .tools
                    .iter()
                    .filter(|t| mcp_tool_requires_approval(server.trust, t))
                    .map(|t| t.exposed_name.clone())
                    .collect(),
            },
        );
    }

    fn gate(&self, server: McpServerId) -> Option<Gate> {
        self.shared.gates.read().ok()?.get(&server).cloned()
    }

    /// Forget which servers a finished run loaded (on-demand mode).
    pub fn forget_run(&self, run: aai_core::id::RunId) {
        self.shared.builtin.forget(run);
    }

    /// Whether the server's tools are currently open to employees, as last seen.
    pub fn is_open(&self, server: McpServerId) -> bool {
        self.gate(server).is_some_and(|g| g.open)
    }
}

fn caller_scope(company: Option<String>, employee: String) -> CallScope {
    CallScope {
        company_id: company,
        employee_id: Some(employee),
        task_ref: None,
    }
}

impl ToolOffer for McpToolset {
    fn offered(&self, run: &Run, tool: &ToolDescriptor) -> bool {
        if builtin::is_builtin(&tool.id) {
            return builtin::offered_to(self, run, &tool.id, None);
        }
        let server = match self.shared.tools.read() {
            Ok(tools) => match tools.get(&tool.id) {
                Some(server) => *server,
                // Not one of ours: not this filter's decision.
                None => return !tool.id.starts_with("mcp."),
            },
            Err(_) => return false,
        };
        self.gate(server).is_some_and(|g| {
            g.open
                && g.scope.permits(&caller_scope(
                    run.company_id.map(|c| c.to_string()),
                    run.employee_id.to_string(),
                ))
        }) && self.shared.builtin.loaded(run.id, server)
    }

    /// The built-ins only to runs granted at least one open, in-scope server.
    fn offered_with(&self, run: &Run, tool: &ToolDescriptor, granted: &PermissionSet) -> bool {
        if builtin::is_builtin(&tool.id) {
            return builtin::offered_to(self, run, &tool.id, Some(granted));
        }
        self.offered(run, tool)
    }
}
