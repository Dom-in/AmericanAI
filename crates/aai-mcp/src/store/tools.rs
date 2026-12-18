//! Stored tool definitions and their policies.

use super::*;

impl McpStore {
    // --- tools ---------------------------------------------------------------

    pub async fn tools_of(&self, server: McpServerId) -> McpResult<Vec<StoredTool>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE server_id=? ORDER BY name"
        )))
        .bind(server.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(tool_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn all_tools(&self) -> McpResult<Vec<StoredTool>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools ORDER BY exposed_name"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(tool_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn tool(&self, server: McpServerId, name: &str) -> McpResult<Option<StoredTool>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE server_id=? AND name=?"
        )))
        .bind(server.to_string())
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(tool_from_row).transpose()?)
    }

    pub async fn tool_by_exposed_name(&self, exposed_name: &str) -> McpResult<Option<StoredTool>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE exposed_name=?"
        )))
        .bind(exposed_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(tool_from_row).transpose()?)
    }

    /// Lower-cased exposed names already assigned to any tool.
    pub async fn exposed_names(&self) -> McpResult<Vec<String>> {
        let rows = sqlx::query("SELECT exposed_name FROM mcp_tools")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(|r| r.get::<String, _>("exposed_name").to_ascii_lowercase())
            .collect())
    }

    pub async fn insert_tool(&self, t: &StoredTool) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_tools ({TOOL_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(t.server_id.to_string())
        .bind(&t.name)
        .bind(&t.exposed_name)
        .bind(&t.title)
        .bind(&t.description)
        .bind(t.input_schema.to_string())
        .bind(t.output_schema.as_ref().map(Value::to_string))
        .bind(t.annotations.as_ref().map(Value::to_string))
        .bind(&t.definition_hash)
        .bind(&t.approved_hash)
        .bind(t.approved_definition.as_ref().map(Value::to_string))
        .bind(&t.approved_by)
        .bind(t.approved_at.map(ts))
        .bind(t.policy.enabled)
        .bind(enum_str(&t.policy.risk)?)
        .bind(enum_str(&t.policy.side_effect)?)
        .bind(t.policy.requires_approval)
        .bind(t.present)
        .bind(ts(t.first_seen_at))
        .bind(ts(t.last_seen_at))
        .bind(t.changed_at.map(ts))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record the definition a server currently advertises for a known tool.
    pub async fn update_tool_definition(
        &self,
        server: McpServerId,
        definition: &ToolDefinition,
        hash: &str,
        changed_at: Option<DateTime<Utc>>,
    ) -> McpResult<()> {
        sqlx::query(
            "UPDATE mcp_tools SET title=?, description=?, input_schema=?, output_schema=?, annotations=?, definition_hash=?, present=1, last_seen_at=?,
             changed_at=COALESCE(?, changed_at) WHERE server_id=? AND name=?",
        )
        .bind(&definition.title)
        .bind(&definition.description)
        .bind(definition.input_schema.to_string())
        .bind(definition.output_schema.as_ref().map(Value::to_string))
        .bind(definition.annotations.as_ref().map(Value::to_string))
        .bind(hash)
        .bind(ts(aai_core::now()))
        .bind(changed_at.map(ts))
        .bind(server.to_string())
        .bind(&definition.name)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_tool_present(
        &self,
        server: McpServerId,
        name: &str,
        present: bool,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET present=? WHERE server_id=? AND name=?")
            .bind(present)
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_tool_policy(
        &self,
        server: McpServerId,
        name: &str,
        policy: &ToolPolicy,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET enabled=?, risk=?, side_effect=?, requires_approval=? WHERE server_id=? AND name=?")
            .bind(policy.enabled)
            .bind(enum_str(&policy.risk)?)
            .bind(enum_str(&policy.side_effect)?)
            .bind(policy.requires_approval)
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Record that the user approved exactly the definition with `hash`.
    pub async fn approve_tool(
        &self,
        server: McpServerId,
        name: &str,
        hash: &str,
        definition: &Value,
        approved_by: &str,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET approved_hash=?, approved_definition=?, approved_by=?, approved_at=?, changed_at=NULL WHERE server_id=? AND name=?")
            .bind(hash)
            .bind(definition.to_string())
            .bind(approved_by)
            .bind(ts(aai_core::now()))
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
