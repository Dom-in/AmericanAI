//! Call records, the server log and workforce approvals.

use super::*;

impl McpStore {
    // --- audit -----------------------------------------------------------------

    pub async fn insert_call(&self, c: &McpCallRecord) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_calls ({CALL_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(c.id.to_string())
        .bind(c.server_id.to_string())
        .bind(&c.tool)
        .bind(&c.exposed_name)
        .bind(&c.company_id)
        .bind(&c.employee_id)
        .bind(&c.task_ref)
        .bind(&c.args_digest)
        .bind(&c.approved_by)
        .bind(enum_str(&c.outcome)?)
        .bind(&c.error)
        .bind(i64::try_from(c.duration_ms).unwrap_or(i64::MAX))
        .bind(i64::try_from(c.result_bytes).unwrap_or(i64::MAX))
        .bind(c.truncated)
        .bind(ts(c.at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent calls first, optionally for one server.
    pub async fn calls(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpCallRecord>> {
        let limit = limit.clamp(1, 1000);
        let rows = match server {
            Some(server) => {
                sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {CALL_COLS} FROM mcp_calls WHERE server_id=? ORDER BY at DESC, id DESC LIMIT ?")))
                    .bind(server.to_string())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {CALL_COLS} FROM mcp_calls ORDER BY at DESC, id DESC LIMIT ?"))).bind(limit).fetch_all(&self.pool).await?,
        };
        Ok(rows.iter().map(call_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn insert_log(&self, entry: &McpLogEntry) -> McpResult<()> {
        sqlx::query(
            "INSERT INTO mcp_log (id, server_id, kind, summary, detail, at) VALUES (?,?,?,?,?,?)",
        )
        .bind(entry.id.to_string())
        .bind(entry.server_id.to_string())
        .bind(&entry.kind)
        .bind(&entry.summary)
        .bind(entry.detail.to_string())
        .bind(ts(entry.at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent log entries first, optionally for one server.
    pub async fn log(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpLogEntry>> {
        let limit = limit.clamp(1, 1000);
        let rows = match server {
            Some(server) => {
                sqlx::query("SELECT id, server_id, kind, summary, detail, at FROM mcp_log WHERE server_id=? ORDER BY at DESC, id DESC LIMIT ?")
                    .bind(server.to_string())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query("SELECT id, server_id, kind, summary, detail, at FROM mcp_log ORDER BY at DESC, id DESC LIMIT ?").bind(limit).fetch_all(&self.pool).await?,
        };
        rows.iter()
            .map(|r| {
                let id: String = r.get("id");
                let server_id: String = r.get("server_id");
                Ok(McpLogEntry {
                    id: Uuid::parse_str(&id)
                        .map_err(|_| StorageError::Corrupt(format!("mcp log id {id}")))?,
                    server_id: server_id
                        .parse()
                        .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
                    kind: r.get("kind"),
                    summary: r.get("summary"),
                    detail: serde_json::from_str(r.get("detail")).map_err(StorageError::from)?,
                    at: parse_ts(r.get("at"))?,
                })
            })
            .collect::<Result<_, StorageError>>()
            .map_err(McpError::from)
    }

    // --- workforce approvals ---------------------------------------------------

    /// The owner's approval to let employees use the server's tools, if any.
    pub async fn workforce_approval(
        &self,
        id: McpServerId,
    ) -> McpResult<Option<crate::manager::WorkforceApproval>> {
        let row = sqlx::query("SELECT tool_list_hash, risk_overrides, approved_by, approved_at FROM mcp_workforce_approvals WHERE server_id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => Ok(Some(crate::manager::WorkforceApproval {
                tool_list_hash: r.get("tool_list_hash"),
                risk_overrides: serde_json::from_str(r.get("risk_overrides"))
                    .map_err(StorageError::from)?,
                approved_by: r.get("approved_by"),
                approved_at: parse_ts(r.get("approved_at"))?,
            })),
            None => Ok(None),
        }
    }

    pub async fn set_workforce_approval(
        &self,
        id: McpServerId,
        approval: &crate::manager::WorkforceApproval,
    ) -> McpResult<()> {
        let overrides =
            serde_json::to_string(&approval.risk_overrides).map_err(StorageError::from)?;
        sqlx::query(
            "INSERT INTO mcp_workforce_approvals (server_id, tool_list_hash, risk_overrides, approved_by, approved_at) VALUES (?,?,?,?,?)
             ON CONFLICT(server_id) DO UPDATE SET tool_list_hash=excluded.tool_list_hash, risk_overrides=excluded.risk_overrides,
             approved_by=excluded.approved_by, approved_at=excluded.approved_at",
        )
        .bind(id.to_string())
        .bind(&approval.tool_list_hash)
        .bind(overrides)
        .bind(&approval.approved_by)
        .bind(ts(approval.approved_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Remove the approval. Returns whether there was one.
    pub async fn clear_workforce_approval(&self, id: McpServerId) -> McpResult<bool> {
        let done = sqlx::query("DELETE FROM mcp_workforce_approvals WHERE server_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
