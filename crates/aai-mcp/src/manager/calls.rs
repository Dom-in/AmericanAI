//! Calling tools, with every gate checked in application code and every
//! attempt written to the audit trail.

use super::McpManager;
use crate::client::CallOptions;
use crate::config::{CallScope, McpServer, McpServerId, TrustLevel};
use crate::error::{McpError, McpResult};
use crate::hash::hash_json;
use crate::model_view::check_arguments;
use crate::policy::{ApprovalState, SideEffectClass};
use crate::protocol::types::{Progress, RawContent, RawToolResult, ResourceInfo};
use crate::result::{McpToolResult, ResultLimits};
use crate::sanitize::sanitize_line;
use crate::store::{CallOutcome, McpCallRecord, StoredTool};
use aai_core::RiskLevel;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Proof that a human approved one specific call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallApproval {
    /// Who approved (user id or name), for the audit trail.
    pub approved_by: String,
    /// The digest of the arguments that were approved ([`CallPreview::args_digest`]).
    /// A call with different arguments is not covered.
    pub args_digest: String,
}

/// What a call would be, for the approval prompt. Nothing is executed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallPreview {
    pub server_id: McpServerId,
    pub server_name: String,
    /// The server's own tool name.
    pub tool: String,
    pub exposed_name: String,
    pub risk: RiskLevel,
    pub side_effect: SideEffectClass,
    /// The call will be refused without a matching [`CallApproval`].
    pub requires_approval: bool,
    pub args_digest: String,
}

/// A tool call with all its options.
#[derive(Debug, Clone)]
pub struct CallRequest {
    pub scope: CallScope,
    /// The exposed name, `mcp.<slug>.<tool>`.
    pub tool: String,
    /// A JSON object (or null for no arguments).
    pub arguments: Value,
    pub approval: Option<CallApproval>,
    /// Overrides the configured call timeout.
    pub timeout: Option<Duration>,
    pub cancel: CancellationToken,
    /// Receives the server's progress reports for this call.
    pub progress: Option<mpsc::UnboundedSender<Progress>>,
    /// The call is made on behalf of an AI employee: it is refused with
    /// [`McpError::WorkforceNotApproved`] unless the owner approved the
    /// server's current tool list for employees
    /// ([`McpManager::approve_for_workforce`]). Checked before connecting and
    /// again after the tool list was refreshed, just before the call is sent.
    pub for_workforce: bool,
}

impl CallRequest {
    pub fn new(scope: CallScope, tool: impl Into<String>, arguments: Value) -> Self {
        Self {
            scope,
            tool: tool.into(),
            arguments,
            approval: None,
            timeout: None,
            cancel: CancellationToken::new(),
            progress: None,
            for_workforce: false,
        }
    }
}

/// A call that passed lookup, with what is needed to check and audit it.
struct Resolved {
    server: McpServer,
    tool: StoredTool,
    arguments: Value,
    args_digest: String,
}

fn needs_approval(server: &McpServer, tool: &StoredTool) -> bool {
    tool.policy.requires_approval
        || server.trust == TrustLevel::Untrusted
        || tool.policy.risk == RiskLevel::Critical
}

impl McpManager {
    async fn resolve(&self, exposed_name: &str, arguments: Value) -> McpResult<Resolved> {
        let tool = self
            .inner
            .store
            .tool_by_exposed_name(exposed_name)
            .await?
            .ok_or_else(|| McpError::not_found("mcp tool", sanitize_line(exposed_name, 200)))?;
        let server = self.get_server(tool.server_id).await?;
        let arguments = match arguments {
            Value::Null => Value::Object(Map::new()),
            object @ Value::Object(_) => object,
            _ => {
                return Err(McpError::Invalid(
                    "tool arguments must be a JSON object".into(),
                ));
            }
        };
        let args_digest = hash_json(&arguments);
        Ok(Resolved {
            server,
            tool,
            arguments,
            args_digest,
        })
    }

    /// Everything that must hold before a call may reach a server. Checked
    /// here, in application code; nothing a server or a model says changes it.
    fn authorize(
        &self,
        resolved: &Resolved,
        scope: &CallScope,
        approval: Option<&CallApproval>,
    ) -> McpResult<()> {
        let Resolved {
            server,
            tool,
            arguments,
            args_digest,
        } = resolved;
        let name = &tool.exposed_name;
        if !server.enabled {
            return Err(McpError::ServerDisabled(server.name.clone()));
        }
        if !server.scope.permits(scope) {
            return Err(McpError::ScopeDenied(format!(
                "MCP server {} is not available to this caller",
                server.name
            )));
        }
        if !tool.present {
            return Err(McpError::ToolUnavailable(name.clone()));
        }
        match tool.approval_state() {
            ApprovalState::Approved => {}
            ApprovalState::PendingReview => return Err(McpError::ToolNotApproved(name.clone())),
            ApprovalState::DefinitionChanged => {
                return Err(McpError::ToolDefinitionChanged(name.clone()));
            }
        }
        if !tool.policy.enabled {
            return Err(McpError::ToolDisabled(name.clone()));
        }
        if arguments.to_string().len() > self.inner.config.max_argument_bytes {
            return Err(McpError::Invalid(format!(
                "tool arguments exceed {} bytes",
                self.inner.config.max_argument_bytes
            )));
        }
        if needs_approval(server, tool) && approval.is_none_or(|a| a.args_digest != *args_digest) {
            return Err(McpError::ApprovalRequired {
                tool: name.clone(),
                risk: tool.policy.risk,
                args_digest: args_digest.clone(),
            });
        }
        Ok(())
    }

    /// Describe a call without making it: its risk, whether it needs approval,
    /// and the argument digest an approval must be bound to. Fails for the
    /// same policy reasons the call itself would (except a missing approval).
    pub async fn preview_call(
        &self,
        scope: &CallScope,
        tool: &str,
        arguments: &Value,
    ) -> McpResult<CallPreview> {
        let resolved = self.resolve(tool, arguments.clone()).await?;
        let requires_approval = needs_approval(&resolved.server, &resolved.tool);
        let stand_in = CallApproval {
            approved_by: String::new(),
            args_digest: resolved.args_digest.clone(),
        };
        self.authorize(&resolved, scope, Some(&stand_in))?;
        self.pass_gate(
            &resolved.server,
            scope,
            &resolved.tool.name,
            &resolved.arguments,
        )
        .await?;
        Ok(CallPreview {
            server_id: resolved.server.id,
            server_name: resolved.server.name.clone(),
            tool: sanitize_line(&resolved.tool.name, 128),
            exposed_name: resolved.tool.exposed_name.clone(),
            risk: resolved.tool.policy.risk,
            side_effect: resolved.tool.policy.side_effect,
            requires_approval,
            args_digest: resolved.args_digest,
        })
    }

    /// Call a tool by its exposed name on behalf of `scope`. Tools that
    /// require approval are refused with [`McpError::ApprovalRequired`]; use
    /// [`McpManager::call_with`] to supply the approval.
    pub async fn call(
        &self,
        scope: &CallScope,
        tool: &str,
        arguments: Value,
        cancel: CancellationToken,
    ) -> McpResult<McpToolResult> {
        self.call_with(CallRequest {
            cancel,
            ..CallRequest::new(scope.clone(), tool, arguments)
        })
        .await
    }

    /// Call a tool. The result is untrusted content; an `Err` means the call
    /// did not produce a tool result at all.
    pub async fn call_with(&self, request: CallRequest) -> McpResult<McpToolResult> {
        let started = Instant::now();
        let resolved = self
            .resolve(&request.tool, request.arguments.clone())
            .await?;
        let outcome = self.execute(&resolved, &request, started).await;

        let (kind, error, result_bytes, truncated) = match &outcome {
            Ok(result) if result.is_error => (
                CallOutcome::ToolError,
                None,
                result.original_bytes,
                result.truncated,
            ),
            Ok(result) => (
                CallOutcome::Ok,
                None,
                result.original_bytes,
                result.truncated,
            ),
            Err(error) => {
                let kind = match error {
                    McpError::Timeout { .. } => CallOutcome::Timeout,
                    McpError::Cancelled => CallOutcome::Cancelled,
                    McpError::ServerDisabled(_)
                    | McpError::ScopeDenied(_)
                    | McpError::ToolUnavailable(_)
                    | McpError::WorkforceNotApproved(_)
                    | McpError::ToolNotApproved(_)
                    | McpError::ToolDefinitionChanged(_)
                    | McpError::ToolDisabled(_)
                    | McpError::Invalid(_)
                    | McpError::ApprovalRequired { .. }
                    | McpError::LaunchApprovalRequired { .. } => CallOutcome::Denied,
                    _ => CallOutcome::Failed,
                };
                (
                    kind,
                    Some(format!(
                        "{}: {}",
                        error.kind(),
                        sanitize_line(&error.to_string(), 500)
                    )),
                    0,
                    false,
                )
            }
        };
        let record = McpCallRecord {
            id: Uuid::now_v7(),
            server_id: resolved.server.id,
            tool: resolved.tool.name.clone(),
            exposed_name: resolved.tool.exposed_name.clone(),
            company_id: request.scope.company_id.clone(),
            employee_id: request.scope.employee_id.clone(),
            task_ref: request.scope.task_ref.clone(),
            args_digest: resolved.args_digest.clone(),
            approved_by: request
                .approval
                .as_ref()
                .filter(|a| a.args_digest == resolved.args_digest)
                .map(|a| a.approved_by.clone()),
            outcome: kind,
            error,
            duration_ms: started.elapsed().as_millis() as u64,
            result_bytes,
            truncated,
            at: aai_core::now(),
        };
        // An unauditable call must not look like a successful one.
        self.inner.store.insert_call(&record).await?;
        outcome
    }

    async fn execute(
        &self,
        resolved: &Resolved,
        request: &CallRequest,
        started: Instant,
    ) -> McpResult<McpToolResult> {
        self.authorize(resolved, &request.scope, request.approval.as_ref())?;
        let server = &resolved.server;
        if request.for_workforce {
            self.check_workforce(server).await?;
        }
        self.pass_gate(
            server,
            &request.scope,
            &resolved.tool.name,
            &resolved.arguments,
        )
        .await?;
        let conn = self.ensure_connected(server).await?;
        let slot = self.inner.slot(server.id);

        // Connecting (or an expired list) may just have revealed that the tool
        // changed or vanished: decide on the table as it is now, not as it was.
        self.refresh_if_stale(server, &slot, &conn).await?;
        let tool = self
            .inner
            .store
            .tool(server.id, &resolved.tool.name)
            .await?
            .ok_or_else(|| McpError::ToolUnavailable(resolved.tool.exposed_name.clone()))?;
        let current = Resolved {
            server: server.clone(),
            tool,
            arguments: resolved.arguments.clone(),
            args_digest: resolved.args_digest.clone(),
        };
        self.authorize(&current, &request.scope, request.approval.as_ref())?;
        if request.for_workforce {
            self.check_workforce(server).await?;
        }

        // Models see a compact schema; calls are checked against the full one.
        check_arguments(&current.tool.input_schema, &current.arguments).map_err(|reason| {
            McpError::Invalid(format!("{}: {reason}", current.tool.exposed_name))
        })?;

        // Again: connecting takes time, and what is connected to whom may have changed.
        self.pass_gate(
            &current.server,
            &request.scope,
            &current.tool.name,
            &current.arguments,
        )
        .await?;

        let options = CallOptions {
            timeout: request.timeout.unwrap_or(self.inner.config.call_timeout),
            cancel: request.cancel.clone(),
            progress: request.progress.clone(),
        };
        slot.state.lock().in_flight += 1;
        let raw = conn
            .client
            .call_tool(
                &current.tool.name,
                current.arguments.clone(),
                Some(&current.tool.input_schema),
                options,
            )
            .await;
        {
            let mut state = slot.state.lock();
            state.in_flight = state.in_flight.saturating_sub(1);
            state.last_used = Instant::now();
        }
        match raw {
            Ok(raw) => {
                slot.mark_healthy();
                let hard = self.inner.config.result_limits;
                let limits = ResultLimits {
                    max_text_bytes: hard
                        .max_text_bytes
                        .min(self.token_caps_for(&server.slug).result_text_bytes),
                    ..hard
                };
                Ok(McpToolResult::from_raw(
                    &current.tool.exposed_name,
                    &server.slug,
                    raw,
                    &limits,
                    started.elapsed().as_millis() as u64,
                ))
            }
            Err(error) => {
                if let McpError::ConnectionClosed(reason) = &error {
                    self.note_crash(server.id, &slot, &conn, reason).await;
                }
                Err(error)
            }
        }
    }

    // --- resources (for the user interface; not exposed to models) -----------

    /// Resources a server offers. Names and descriptions are untrusted and sanitised.
    pub async fn list_resources(&self, id: McpServerId) -> McpResult<Vec<ResourceInfo>> {
        let server = self.get_server(id).await?;
        let conn = self.ensure_connected(&server).await?;
        let resources = conn.client.list_resources().await?;
        Ok(resources
            .into_iter()
            .map(|r| ResourceInfo {
                uri: sanitize_line(&r.uri, 2000),
                name: sanitize_line(&r.name, 200),
                description: r.description.map(|d| sanitize_line(&d, 1000)),
                mime_type: r.mime_type.map(|m| sanitize_line(&m, 100)),
            })
            .collect())
    }

    /// Read a resource. The contents are returned under the same caps and
    /// untrusted framing as a tool result.
    pub async fn read_resource(&self, id: McpServerId, uri: &str) -> McpResult<McpToolResult> {
        let started = Instant::now();
        let server = self.get_server(id).await?;
        let conn = self.ensure_connected(&server).await?;
        let contents = conn.client.read_resource(uri).await?;
        let raw = RawToolResult {
            content: contents
                .into_iter()
                .map(|c| RawContent::Resource {
                    uri: c.uri,
                    mime_type: c.mime_type,
                    text: c.text,
                    blob: c.blob,
                })
                .collect(),
            structured: None,
            is_error: false,
        };
        Ok(McpToolResult::from_raw(
            "resources/read",
            &server.slug,
            raw,
            &self.inner.config.result_limits,
            started.elapsed().as_millis() as u64,
        ))
    }
}
