-- The owner's approval to let AI employees use an MCP server's tools (aai-mcp,
-- adapted into the tool registry by aai-workforce).
--
-- Bound to a hash of the server's whole advertised tool list (every tool's
-- name and definition hash). When the server later advertises a different
-- list (a tool added, removed or changed), the row is deleted and the
-- server's tools are unavailable to employees until the owner approves the
-- new list. Changing the list back does not restore a deleted approval.
CREATE TABLE mcp_workforce_approvals (
    server_id      TEXT PRIMARY KEY NOT NULL REFERENCES mcp_servers(id) ON DELETE CASCADE,
    tool_list_hash TEXT NOT NULL,                -- SHA-256 over the sorted (name, definition_hash) list
    risk_overrides TEXT NOT NULL,                -- JSON object: exposed tool name -> risk the owner chose
    approved_by    TEXT NOT NULL,
    approved_at    TEXT NOT NULL
);
