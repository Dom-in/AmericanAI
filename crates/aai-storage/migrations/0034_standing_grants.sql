-- Scoped approval grants (aai-security::grants): "Always allow" standing
-- grants and "Allow for this run" grants, the company switch that forbids
-- standing grants, the record of ended runs, and the one-time approvals that
-- grant suggestions are counted from.
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC, fixed micros format so
-- they compare lexicographically). Company / employee / run ids are loose
-- references (no foreign keys), like the audit trail: a grant record outlives
-- what it describes. Rows are never deleted; revocation sets revoked_at.

CREATE TABLE security_grants (
    id                 TEXT PRIMARY KEY NOT NULL,
    kind               TEXT NOT NULL CHECK (kind IN ('standing', 'run')),
    company_id         TEXT NOT NULL,
    employee_id        TEXT NOT NULL,
    run_id             TEXT,                       -- set exactly for kind = 'run'
    tool               TEXT NOT NULL,
    action_kind        TEXT NOT NULL,
    max_risk           TEXT NOT NULL CHECK (max_risk IN ('low', 'medium', 'high')),
    arg_scope          TEXT NOT NULL CHECK (arg_scope IN ('exact', 'read_pattern')),
    arg_fingerprint    TEXT,                       -- SHA-256 of canonical arguments, for 'exact'
    arg_pattern        TEXT,                       -- ArgPattern JSON, for 'read_pattern'
    working_folder     TEXT NOT NULL,              -- normalised: '/' separators, lower case, no trailing '/'
    summary            TEXT NOT NULL,
    created_by_user    TEXT NOT NULL,
    created_by_session TEXT NOT NULL,
    created_at         TEXT NOT NULL,
    expires_at         TEXT NOT NULL,
    create_audit_seq   INTEGER NOT NULL,
    revoked_at         TEXT,
    revoked_by         TEXT,
    revoke_reason      TEXT,
    use_count          INTEGER NOT NULL DEFAULT 0,
    last_used_at       TEXT,
    CHECK ((kind = 'run') = (run_id IS NOT NULL)),
    CHECK ((arg_scope = 'exact') = (arg_fingerprint IS NOT NULL)),
    CHECK ((arg_scope = 'read_pattern') = (arg_pattern IS NOT NULL)),
    CHECK (arg_scope = 'exact' OR (action_kind = 'read' AND max_risk = 'low'))
);
-- Matching a call: active grants of one employee for one tool in one folder.
CREATE INDEX idx_security_grants_match
    ON security_grants(company_id, employee_id, tool, action_kind, working_folder)
    WHERE revoked_at IS NULL;
-- Listing per company (and employee), newest first.
CREATE INDEX idx_security_grants_company
    ON security_grants(company_id, employee_id, created_at);
-- Ending a run.
CREATE INDEX idx_security_grants_run
    ON security_grants(run_id)
    WHERE run_id IS NOT NULL;

-- Per-company switch: 1 = standing grants are forbidden (no new ones; existing
-- ones stop matching and are revoked when the switch is turned on).
CREATE TABLE security_grant_settings (
    company_id      TEXT PRIMARY KEY NOT NULL,
    forbid_standing INTEGER NOT NULL CHECK (forbid_standing IN (0, 1)),
    updated_at      TEXT NOT NULL,
    updated_by      TEXT NOT NULL
);

-- Runs that have ended. A run grant never matches, and cannot be created,
-- for a run listed here.
CREATE TABLE security_grant_ended_runs (
    run_id   TEXT PRIMARY KEY NOT NULL,
    ended_at TEXT NOT NULL
);

-- One-time human approvals, keyed by the audit row of the decision (so one
-- decision is counted once). Grant suggestions are counted from here.
CREATE TABLE security_grant_approvals (
    audit_seq       INTEGER PRIMARY KEY NOT NULL,
    company_id      TEXT NOT NULL,
    employee_id     TEXT NOT NULL,
    tool            TEXT NOT NULL,
    action_kind     TEXT NOT NULL,
    arg_fingerprint TEXT NOT NULL,
    working_folder  TEXT NOT NULL,
    risk            TEXT NOT NULL,
    decided_by      TEXT NOT NULL,
    approved_at     TEXT NOT NULL
);
CREATE INDEX idx_security_grant_approvals_same
    ON security_grant_approvals(company_id, employee_id, tool, action_kind, arg_fingerprint, working_folder, approved_at);
