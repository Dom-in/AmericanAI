//! Approving, configuring and disabling MCP tools.

use super::*;

impl McpManager {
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
}
