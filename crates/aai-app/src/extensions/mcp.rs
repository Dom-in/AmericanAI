//! MCP servers, as the owner manages them.
//!
//! Every change is a human decision: authorised (`mcp_server.install` on the
//! installation) and recorded in the audit trail before it is applied; a
//! change that is then refused is recorded as failed. The steps before an
//! employee can call a server's tool, in order:
//!
//! 1. add the server (it starts untrusted);
//! 2. for a local program, approve its exact launch command;
//! 3. connect and read its tool list;
//! 4. review and enable each tool you want;
//! 5. raise its trust to standard once you have checked it;
//! 6. approve its whole tool list for employees (bound to a hash: any change
//!    by the server withdraws it);
//! 7. grant `mcp.<slug>` to the company and to the employee (`grants`).
//!
//! Approved servers reach employees after a restart (tools are registered at
//! start); withdrawing takes effect at once.

use crate::AppCore;

// For the command layer.
use aai_core::{CoreError, CoreResult, RiskLevel};
use aai_mcp::{
    AccessScope, HttpAuth, HttpConfig, LaunchStatus, McpServer, McpServerPatch, McpToolInfo,
    McpTransport, NewMcpServer, SignInStatus, StdioConfig, ToolPolicyPatch, TrustLevel,
    WorkforceServer,
};
pub use aai_mcp::{McpServerId, McpToolInfo as McpTool, ToolSyncReport, TrustLevel as McpTrust};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A new server, as the owner describes it.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NewServerInput {
    /// A local program started by the application.
    Local {
        name: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
    /// A remote server over HTTPS (or HTTP on this computer).
    Remote { name: String, url: String },
}

/// One server, with everything that decides whether employees may use it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct McpServerView {
    pub server: McpServer,
    /// Command line or URL, credentials shown as references.
    pub target: String,
    pub launch: LaunchStatus,
    pub workforce: WorkforceServer,
    /// Every tool with its review state.
    pub tools: Vec<McpToolInfo>,
    /// Tools of this server registered for employees when the app started.
    pub registered_at_start: Vec<String>,
    /// Approved for employees but not yet registered: takes effect after a restart.
    pub restart_needed: bool,
    /// `mcp.<slug>`: the grant companies and employees need.
    pub permission: String,
    /// The browser sign-in, if the owner signed in.
    pub sign_in: Option<SignInStatus>,
    /// A remote server without a typed-in token: a browser sign-in is
    /// possible if the server offers one.
    pub can_sign_in: bool,
}

impl AppCore {
    pub async fn mcp_servers(&self) -> CoreResult<Vec<McpServerView>> {
        let mut out = Vec::new();
        for server in self.mcp.list_servers().await? {
            out.push(self.mcp_view(server).await?);
        }
        Ok(out)
    }

    pub async fn mcp_server(&self, id: McpServerId) -> CoreResult<McpServerView> {
        let server = self.mcp.get_server(id).await?;
        self.mcp_view(server).await
    }

    async fn mcp_view(&self, server: McpServer) -> CoreResult<McpServerView> {
        let workforce = self.mcp.workforce_server(server.id).await?;
        let prefix = format!("{}.", aai_workforce::mcp_permission(&server.slug));
        let registered_at_start: Vec<String> = self
            .mcp_registration
            .registered
            .iter()
            .filter(|id| id.starts_with(&prefix))
            .cloned()
            .collect();
        let usable = workforce.tools.iter().filter(|t| t.usable).count();
        Ok(McpServerView {
            target: match &server.transport {
                McpTransport::Stdio(c) => c.display_command(),
                McpTransport::Http(c) => c.url.clone(),
            },
            launch: self.mcp.launch_status(server.id).await?,
            tools: self.mcp.list_tools(Some(server.id)).await?,
            restart_needed: workforce.exposable() && registered_at_start.len() < usable,
            registered_at_start,
            permission: aai_workforce::mcp_permission(&server.slug),
            sign_in: self.mcp.sign_in_status(server.id).await?,
            can_sign_in: matches!(
                &server.transport,
                McpTransport::Http(c) if matches!(c.auth, HttpAuth::None | HttpAuth::OAuth)
            ),
            workforce,
            server,
        })
    }

    /// Add a server. It starts untrusted and, for a local program, nothing
    /// runs until its launch command is approved.
    pub async fn mcp_server_add(
        &self,
        actor: &Actor,
        input: NewServerInput,
    ) -> CoreResult<McpServerView> {
        let (name, transport, detail) = match input {
            NewServerInput::Local {
                name,
                command,
                args,
            } => {
                let detail = json!({ "command": command, "args": args });
                (
                    name,
                    McpTransport::Stdio(StdioConfig::new(command.trim(), args)),
                    detail,
                )
            }
            NewServerInput::Remote { name, url } => {
                let detail = json!({ "url": url });
                (
                    name,
                    McpTransport::Http(HttpConfig::new(url.trim())),
                    detail,
                )
            }
        };
        aai_mcp::config::validate(&name, &transport)?;
        let mut new = NewMcpServer::new(name.trim(), transport, AccessScope::everyone());
        new.trust = TrustLevel::Untrusted;
        self.authorise_mcp(actor, "add", detail).await?;
        let added = self.mcp.add_server(new).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "add", &added).await;
        self.mcp_view(added?).await
    }

    /// Approve the exact launch command the owner was shown (`spec_hash`).
    pub async fn mcp_approve_launch(
        &self,
        actor: &Actor,
        id: McpServerId,
        spec_hash: &str,
    ) -> CoreResult<McpServerView> {
        self.authorise_mcp(
            actor,
            "approve_launch",
            json!({ "server_id": id.to_string(), "spec_hash": spec_hash }),
        )
        .await?;
        let r = self
            .mcp
            .approve_launch(id, spec_hash, &decided_by(actor))
            .await
            .map_err(CoreError::from);
        self.audit_mcp_failure(actor, "approve_launch", &r).await;
        r?;
        self.mcp_server(id).await
    }

    /// Connect (starting a local program) and read the tool list. New tools
    /// arrive disabled and waiting for review.
    pub async fn mcp_refresh_tools(
        &self,
        actor: &Actor,
        id: McpServerId,
    ) -> CoreResult<ToolSyncReport> {
        self.authorise_mcp(
            actor,
            "refresh_tools",
            json!({ "server_id": id.to_string() }),
        )
        .await?;
        let r = self.mcp.refresh_tools(id).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "refresh_tools", &r).await;
        r
    }

    /// Approve one tool's current definition (`definition_hash`) and enable it,
    /// or disable it (`enable == false`).
    pub async fn mcp_set_tool(
        &self,
        actor: &Actor,
        id: McpServerId,
        tool: &str,
        definition_hash: Option<&str>,
        enable: bool,
    ) -> CoreResult<McpToolInfo> {
        self.authorise_mcp(
            actor,
            if enable { "enable_tool" } else { "disable_tool" },
            json!({ "server_id": id.to_string(), "tool": tool, "definition_hash": definition_hash }),
        )
        .await?;
        let r = async {
            if enable {
                let hash = definition_hash.ok_or_else(|| {
                    CoreError::Invalid("approve the definition you were shown".into())
                })?;
                self.mcp
                    .approve_tool(id, tool, hash, &decided_by(actor))
                    .await?;
                Ok(self
                    .mcp
                    .set_tool_policy(
                        id,
                        tool,
                        ToolPolicyPatch {
                            enabled: Some(true),
                            ..Default::default()
                        },
                    )
                    .await?)
            } else {
                Ok(self.mcp.disable_tool(id, tool).await?)
            }
        }
        .await;
        self.audit_mcp_failure(actor, "set_tool", &r).await;
        r
    }

    /// Make every employee call of one tool wait for the owner's approval
    /// (`required`), whatever the company's approval policy says, or go back
    /// to the company's policy. Requiring approval applies at once; lifting
    /// it reaches tools registered this session after a restart.
    pub async fn mcp_set_tool_approval(
        &self,
        actor: &Actor,
        id: McpServerId,
        tool: &str,
        required: bool,
    ) -> CoreResult<McpToolInfo> {
        self.authorise_mcp(
            actor,
            "tool_requires_approval",
            json!({ "server_id": id.to_string(), "tool": tool, "requires_approval": required }),
        )
        .await?;
        let r = self
            .mcp
            .set_tool_policy(
                id,
                tool,
                ToolPolicyPatch {
                    requires_approval: Some(required),
                    ..Default::default()
                },
            )
            .await
            .map_err(CoreError::from);
        self.audit_mcp_failure(actor, "tool_requires_approval", &r)
            .await;
        self.refresh_mcp_gates().await;
        r
    }

    /// Change how far the server is trusted, switch it on or off, or say it
    /// works on this PC only (then its tools do not count as going online).
    pub async fn mcp_update_server(
        &self,
        actor: &Actor,
        id: McpServerId,
        trust: Option<TrustLevel>,
        enabled: Option<bool>,
        this_pc_only: Option<bool>,
    ) -> CoreResult<McpServerView> {
        self.authorise_mcp(
            actor,
            "update",
            json!({
                "server_id": id.to_string(),
                "trust": trust,
                "enabled": enabled,
                "this_pc_only": this_pc_only,
            }),
        )
        .await?;
        let patch = McpServerPatch {
            trust,
            enabled,
            this_pc_only,
            ..Default::default()
        };
        let r = self
            .mcp
            .update_server(id, patch)
            .await
            .map_err(CoreError::from);
        self.audit_mcp_failure(actor, "update", &r).await;
        self.refresh_mcp_gates().await;
        self.mcp_view(r?).await
    }

    /// Remove a server: it is signed out of, stopped and its configuration deleted.
    pub async fn mcp_server_remove(&self, actor: &Actor, id: McpServerId) -> CoreResult<()> {
        self.authorise_mcp(actor, "remove", json!({ "server_id": id.to_string() }))
            .await?;
        let r = self.mcp.remove_server(id).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "remove", &r).await;
        self.refresh_mcp_gates().await;
        r
    }

    /// Let AI employees use the server's tools, as listed when the owner
    /// looked (`tool_list_hash`), with optional lower risks per tool.
    pub async fn mcp_approve_for_employees(
        &self,
        actor: &Actor,
        id: McpServerId,
        tool_list_hash: &str,
        risk_overrides: BTreeMap<String, RiskLevel>,
    ) -> CoreResult<McpServerView> {
        self.authorise_mcp(
            actor,
            "approve_for_employees",
            json!({ "server_id": id.to_string(), "tool_list_hash": tool_list_hash, "risk_overrides": risk_overrides }),
        )
        .await?;
        let r = self
            .mcp
            .approve_for_workforce(id, tool_list_hash, risk_overrides, &decided_by(actor))
            .await
            .map_err(CoreError::from);
        self.audit_mcp_failure(actor, "approve_for_employees", &r)
            .await;
        r?;
        self.refresh_mcp_gates().await;
        self.mcp_server(id).await
    }

    /// Withdraw employee use. Takes effect at once.
    pub async fn mcp_revoke_for_employees(
        &self,
        actor: &Actor,
        id: McpServerId,
    ) -> CoreResult<McpServerView> {
        self.authorise_mcp(
            actor,
            "revoke_for_employees",
            json!({ "server_id": id.to_string() }),
        )
        .await?;
        let r = self.mcp.revoke_workforce(id).await.map_err(CoreError::from);
        self.audit_mcp_failure(actor, "revoke_for_employees", &r)
            .await;
        r?;
        self.refresh_mcp_gates().await;
        self.mcp_server(id).await
    }

    /// The slugs of configured servers, for checking grants.
    pub(crate) async fn mcp_slugs(&self) -> CoreResult<Vec<(String, String)>> {
        Ok(self
            .mcp
            .list_servers()
            .await?
            .into_iter()
            .map(|s| (aai_workforce::mcp_permission(&s.slug), s.name))
            .collect())
    }

    /// Whether a server is open to employees in this session.
    pub fn mcp_open(&self, id: McpServerId) -> bool {
        self.mcp_tools.is_open(id)
    }

    pub(crate) async fn refresh_mcp_gates(&self) {
        if let Err(e) = self.mcp_tools.refresh().await {
            tracing::error!(error = %e, "MCP gates could not be refreshed");
        }
    }

    pub(crate) async fn authorise_mcp(
        &self,
        actor: &Actor,
        change: &str,
        mut detail: Value,
    ) -> CoreResult<()> {
        detail["mcp"] = json!(change);
        self.security
            .require_and_record(actor, Action::McpServerInstall, &Resource::App, detail)
            .await?;
        Ok(())
    }

    pub(crate) async fn audit_mcp_failure<T>(
        &self,
        actor: &Actor,
        change: &str,
        outcome: &CoreResult<T>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            Action::McpServerInstall,
            &Resource::App,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "mcp": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that an MCP change was not applied");
        }
    }
}

/// `user:<id>` for a person; the actor kind otherwise (refused before use).
pub(crate) fn decided_by(actor: &Actor) -> String {
    match actor.human() {
        Some(h) => format!("user:{}", h.user_id()),
        None => actor.kind().as_str().to_string(),
    }
}
