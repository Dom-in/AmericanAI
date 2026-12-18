//! What models are offered: compact tool specs and full descriptions.

use super::*;

impl McpManager {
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
