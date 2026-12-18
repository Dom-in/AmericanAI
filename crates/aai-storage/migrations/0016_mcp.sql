-- Model Context Protocol client (aai-mcp).
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by
-- Rust types. company_id / employee_id / task_ref are opaque ids owned by other
-- subsystems; they are deliberately not foreign keys so the audit trail
-- outlives the entity it points at.
--
-- Nothing in these tables is a secret: transports hold secret *references*
-- (resolved through the OS credential store at launch), never values.

-- A configured external tool server.
CREATE TABLE mcp_servers (
    id                TEXT PRIMARY KEY NOT NULL,
    name              TEXT NOT NULL,
    slug              TEXT NOT NULL UNIQUE,      -- namespace segment: mcp.<slug>.<tool>
    transport         TEXT NOT NULL,             -- McpTransport JSON (secret references only)
    enabled           INTEGER NOT NULL DEFAULT 1,
    scope             TEXT NOT NULL,             -- AccessScope JSON
    trust             TEXT NOT NULL,             -- untrusted | standard | trusted
    tool_defaults     TEXT NOT NULL,             -- ToolPolicyDefaults JSON applied to newly discovered tools
    era_hint          TEXT,                      -- modern | legacy: cached result of the era probe
    protocol_version  TEXT,                      -- last negotiated revision
    server_info       TEXT,                      -- self-reported Implementation JSON (display only, untrusted)
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    last_connected_at TEXT,
    last_error        TEXT,
    last_error_at     TEXT
);

-- The user's approval to run a local program, bound to the exact launch spec.
CREATE TABLE mcp_launch_approvals (
    server_id   TEXT PRIMARY KEY NOT NULL REFERENCES mcp_servers(id) ON DELETE CASCADE,
    spec_hash   TEXT NOT NULL,                   -- SHA-256 of the canonical launch spec
    approved_by TEXT NOT NULL,
    approved_at TEXT NOT NULL
);

-- Tools a server advertised, with the user's policy for each. Everything in
-- the definition columns is untrusted server-supplied text.
CREATE TABLE mcp_tools (
    server_id           TEXT NOT NULL REFERENCES mcp_servers(id) ON DELETE CASCADE,
    name                TEXT NOT NULL,           -- the server's own tool name
    exposed_name        TEXT NOT NULL UNIQUE,    -- mcp.<slug>.<tool>, stable once assigned
    title               TEXT,
    description         TEXT NOT NULL,           -- raw, storage-capped
    input_schema        TEXT NOT NULL,           -- JSON Schema as sent by the server
    output_schema       TEXT,
    annotations         TEXT,                    -- server hints, display only
    definition_hash     TEXT NOT NULL,           -- hash of the definition last seen
    approved_hash       TEXT,                    -- hash the user approved; NULL = never reviewed
    approved_definition TEXT,                    -- snapshot of what was approved, for diffing
    approved_by         TEXT,
    approved_at         TEXT,
    enabled             INTEGER NOT NULL DEFAULT 0,
    risk                TEXT NOT NULL,           -- low | medium | high | critical
    side_effect         TEXT NOT NULL,
    requires_approval   INTEGER NOT NULL DEFAULT 1,
    present             INTEGER NOT NULL DEFAULT 1,  -- still advertised by the server
    first_seen_at       TEXT NOT NULL,
    last_seen_at        TEXT NOT NULL,
    changed_at          TEXT,                    -- when the definition last diverged from the approval
    PRIMARY KEY (server_id, name)
);

-- One row per attempted tool call, including refused ones. Arguments are
-- recorded as a digest, never in clear.
CREATE TABLE mcp_calls (
    id           TEXT PRIMARY KEY NOT NULL,
    server_id    TEXT NOT NULL,
    tool         TEXT NOT NULL,
    exposed_name TEXT NOT NULL,
    company_id   TEXT,
    employee_id  TEXT,
    task_ref     TEXT,
    args_digest  TEXT NOT NULL,
    approved_by  TEXT,
    outcome      TEXT NOT NULL,                  -- ok | tool_error | denied | timeout | cancelled | failed
    error        TEXT,
    duration_ms  INTEGER NOT NULL,
    result_bytes INTEGER NOT NULL DEFAULT 0,
    truncated    INTEGER NOT NULL DEFAULT 0,
    at           TEXT NOT NULL
);
CREATE INDEX idx_mcp_calls_server ON mcp_calls(server_id, at);
CREATE INDEX idx_mcp_calls_employee ON mcp_calls(employee_id, at);

-- Security-relevant happenings: approvals, changed tool definitions, crashes.
CREATE TABLE mcp_log (
    id        TEXT PRIMARY KEY NOT NULL,
    server_id TEXT NOT NULL,
    kind      TEXT NOT NULL,
    summary   TEXT NOT NULL,
    detail    TEXT NOT NULL,                     -- JSON
    at        TEXT NOT NULL
);
CREATE INDEX idx_mcp_log_server ON mcp_log(server_id, at);
