-- Agent runtime: provider-independent persistent agent state.
-- A run is one employee working on one objective. Everything needed to
-- continue the run on a different model, or after a crash, lives here.

CREATE TABLE agent_runs (
    id           TEXT PRIMARY KEY NOT NULL,
    employee_id  TEXT NOT NULL,
    company_id   TEXT,
    task_id      TEXT,
    status       TEXT NOT NULL,
    objective    TEXT NOT NULL,
    state        TEXT NOT NULL,      -- RunState JSON: identity, progress notes, current model, counters
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    finished_at  TEXT
);
CREATE INDEX idx_runs_employee ON agent_runs(employee_id, created_at DESC);
CREATE INDEX idx_runs_status ON agent_runs(status);
CREATE INDEX idx_runs_task ON agent_runs(task_id);

-- Transcript in the provider-neutral message format. Append-only checkpoints.
CREATE TABLE run_messages (
    run_id   TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    seq      INTEGER NOT NULL,
    message  TEXT NOT NULL,
    at       TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);

-- Execution record per tool call: written BEFORE the tool runs and updated
-- after. This is what prevents duplicate side effects across model switches
-- and restarts.
CREATE TABLE tool_executions (
    run_id       TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    call_id      TEXT NOT NULL,
    tool         TEXT NOT NULL,
    arguments    TEXT NOT NULL,
    effect       TEXT NOT NULL,     -- read | write | external
    status       TEXT NOT NULL,     -- started | succeeded | failed | uncertain
    result       TEXT,
    started_at   TEXT NOT NULL,
    finished_at  TEXT,
    PRIMARY KEY (run_id, call_id)
);

CREATE TABLE handovers (
    id           TEXT PRIMARY KEY NOT NULL,
    run_id       TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    employee_id  TEXT NOT NULL,
    task_id      TEXT,
    reason       TEXT NOT NULL,
    report       TEXT NOT NULL,     -- HandoverReport JSON
    at           TEXT NOT NULL
);
CREATE INDEX idx_handovers_run ON handovers(run_id, at);
CREATE INDEX idx_handovers_employee ON handovers(employee_id, at DESC);
