//! Row decoding for the MCP tables.

use super::*;

pub(super) fn server_from_row(r: &SqliteRow) -> Result<McpServer, StorageError> {
    let id: String = r.get("id");
    Ok(McpServer {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {id}")))?,
        name: r.get("name"),
        slug: r.get("slug"),
        transport: serde_json::from_str(r.get("transport"))?,
        enabled: r.get("enabled"),
        scope: serde_json::from_str(r.get("scope"))?,
        trust: enum_parse(r.get("trust"))?,
        tool_defaults: serde_json::from_str(r.get("tool_defaults"))?,
        this_pc_only: r.get("this_pc_only"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        last_connected_at: opt_ts(r.get("last_connected_at"))?,
        last_error: r.get("last_error"),
        last_error_at: opt_ts(r.get("last_error_at"))?,
    })
}

pub(super) fn tool_from_row(r: &SqliteRow) -> Result<StoredTool, StorageError> {
    let server_id: String = r.get("server_id");
    Ok(StoredTool {
        server_id: server_id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
        name: r.get("name"),
        exposed_name: r.get("exposed_name"),
        title: r.get("title"),
        description: r.get("description"),
        input_schema: serde_json::from_str(r.get("input_schema"))?,
        output_schema: opt_json(r.get("output_schema"))?,
        annotations: opt_json(r.get("annotations"))?,
        definition_hash: r.get("definition_hash"),
        approved_hash: r.get("approved_hash"),
        approved_definition: opt_json(r.get("approved_definition"))?,
        approved_by: r.get("approved_by"),
        approved_at: opt_ts(r.get("approved_at"))?,
        policy: ToolPolicy {
            enabled: r.get("enabled"),
            risk: enum_parse(r.get("risk"))?,
            side_effect: enum_parse(r.get("side_effect"))?,
            requires_approval: r.get("requires_approval"),
        },
        present: r.get("present"),
        first_seen_at: parse_ts(r.get("first_seen_at"))?,
        last_seen_at: parse_ts(r.get("last_seen_at"))?,
        changed_at: opt_ts(r.get("changed_at"))?,
    })
}

pub(super) fn call_from_row(r: &SqliteRow) -> Result<McpCallRecord, StorageError> {
    let id: String = r.get("id");
    let server_id: String = r.get("server_id");
    Ok(McpCallRecord {
        id: Uuid::parse_str(&id).map_err(|_| StorageError::Corrupt(format!("mcp call id {id}")))?,
        server_id: server_id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
        tool: r.get("tool"),
        exposed_name: r.get("exposed_name"),
        company_id: r.get("company_id"),
        employee_id: r.get("employee_id"),
        task_ref: r.get("task_ref"),
        args_digest: r.get("args_digest"),
        approved_by: r.get("approved_by"),
        outcome: enum_parse(r.get("outcome"))?,
        error: r.get("error"),
        duration_ms: r.get::<i64, _>("duration_ms").max(0) as u64,
        result_bytes: r.get::<i64, _>("result_bytes").max(0) as u64,
        truncated: r.get("truncated"),
        at: parse_ts(r.get("at"))?,
    })
}
