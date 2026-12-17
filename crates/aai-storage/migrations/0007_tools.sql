-- Universal Tool System: human approvals and the tool audit trail.
-- Employee/run/task/company ids are loose references (no foreign keys): the
-- audit trail must outlive the entities it describes.

-- One row per tool call that the company's approval policy held for a human.
-- Status moves pending -> approved | rejected, and approved -> executed exactly
-- once (the transition is a conditional UPDATE, so a request cannot be replayed).
CREATE TABLE tool_approvals (
    id              TEXT PRIMARY KEY NOT NULL,
    tool            TEXT NOT NULL,
    tool_version    TEXT NOT NULL,
    arguments       TEXT NOT NULL,      -- exact JSON arguments that will run if approved
    args_digest     TEXT NOT NULL,      -- sha256 of the canonical arguments
    summary         TEXT NOT NULL,      -- human-readable description of the action
    risk            TEXT NOT NULL,      -- low | medium | high | critical
    effect          TEXT NOT NULL,      -- read | write | external
    run_id          TEXT NOT NULL,
    employee_id     TEXT NOT NULL,
    task_id         TEXT,
    company_id      TEXT,
    workspace_root  TEXT NOT NULL,
    status          TEXT NOT NULL,      -- pending | approved | rejected | executed
    decided_by      TEXT,
    decision_note   TEXT,
    outcome         TEXT,               -- audit outcome of the single execution
    created_at      TEXT NOT NULL,
    decided_at      TEXT,
    executed_at     TEXT
);
CREATE INDEX idx_tool_approvals_status ON tool_approvals(status, created_at);
CREATE INDEX idx_tool_approvals_company ON tool_approvals(company_id, status, created_at);
CREATE INDEX idx_tool_approvals_dedupe ON tool_approvals(run_id, tool, args_digest, status);

-- One row per tool invocation attempt, including denied and invalid ones.
-- Arguments are stored as a digest plus a short summary, never verbatim:
-- they can contain file contents or other sensitive material.
CREATE TABLE tool_audit (
    id              TEXT PRIMARY KEY NOT NULL,
    at              TEXT NOT NULL,
    run_id          TEXT NOT NULL,
    employee_id     TEXT NOT NULL,
    task_id         TEXT,
    company_id      TEXT,
    tool            TEXT NOT NULL,
    tool_version    TEXT,
    args_digest     TEXT NOT NULL,
    summary         TEXT NOT NULL,
    risk            TEXT,
    effect          TEXT,
    decision        TEXT NOT NULL,      -- allowed | approved | approval_required | denied_* | invalid_arguments | unknown_tool
    outcome         TEXT NOT NULL,      -- started | success | error | timeout | cancelled | pending_approval | not_run
    error_code      TEXT,
    error           TEXT,
    approval_id     TEXT,
    files_modified  TEXT NOT NULL DEFAULT '[]',
    output_bytes    INTEGER NOT NULL DEFAULT 0,
    truncated       INTEGER NOT NULL DEFAULT 0,
    duration_ms     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_tool_audit_run ON tool_audit(run_id, at);
CREATE INDEX idx_tool_audit_employee ON tool_audit(employee_id, at DESC);
CREATE INDEX idx_tool_audit_tool ON tool_audit(tool, at DESC);
