-- External agents (owned by the aai-extagent crate).
--
-- Owner-configured specs for running a vendor's own coding-agent CLI
-- (Claude Code, Gemini CLI, ...) in an employee's worktree, and the owner's
-- launch approvals. No credential is stored here: vendor logins stay with
-- the vendor CLI, API keys stay in the OS credential store (only a
-- reference is inside spec_json).

CREATE TABLE external_agent_specs (
    id          TEXT PRIMARY KEY NOT NULL,
    -- ExternalAgentSpec JSON, validated in code on every save and launch.
    spec_json   TEXT NOT NULL,
    -- SHA-256 of the spec; approvals are bound to it.
    spec_digest TEXT NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- One row per approval request. scope 'spec' = first use of this exact spec
-- in this company (reusable once approved); scope 'launch' = one launch
-- (companies whose policy asks for every change), consumed when used.
CREATE TABLE external_agent_approvals (
    id           TEXT PRIMARY KEY NOT NULL,
    company_id   TEXT NOT NULL,
    spec_id      TEXT NOT NULL REFERENCES external_agent_specs(id) ON DELETE CASCADE,
    spec_digest  TEXT NOT NULL,
    scope        TEXT NOT NULL CHECK (scope IN ('spec', 'launch')),
    -- Caller's key for a launch-scoped request (run or task id); '' for spec scope.
    launch_ref   TEXT NOT NULL DEFAULT '',
    employee_id  TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected')),
    reason       TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    decided_at   TEXT,
    consumed_at  TEXT
);
CREATE INDEX idx_external_agent_approvals_lookup
    ON external_agent_approvals(company_id, spec_id, spec_digest, scope, launch_ref);
CREATE INDEX idx_external_agent_approvals_pending
    ON external_agent_approvals(status) WHERE status = 'pending';
