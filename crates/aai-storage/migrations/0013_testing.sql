-- Real-application testing and test evidence (aai-wintest).
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by
-- Rust types. task_id / employee_id / project_id are ids owned by other
-- subsystems; they are deliberately not foreign keys so test evidence outlives
-- the entity it points at.

-- Authored scenarios (the full definition is the TestScenario JSON).
CREATE TABLE test_scenarios (
    id          TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL,
    description TEXT NOT NULL,
    project_id  TEXT,
    definition  TEXT NOT NULL,              -- TestScenario JSON
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX idx_test_scenarios_project ON test_scenarios(project_id);

-- One recorded test result. `kind` says how it was obtained and is written
-- once: real_execution only ever comes from the scenario runner. Runs are
-- insert-only; there is no update path.
CREATE TABLE test_runs (
    id            TEXT PRIMARY KEY NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('real_execution', 'code_analysis', 'simulated')),
    status        TEXT NOT NULL CHECK (status IN ('passed', 'failed', 'error', 'aborted')),
    scenario_id   TEXT,                     -- not a foreign key: ad-hoc scenarios need not be stored
    scenario_name TEXT NOT NULL,
    task_id       TEXT,
    employee_id   TEXT,                     -- the tester
    project_id    TEXT,
    environment   TEXT NOT NULL,            -- Environment JSON (machine name is hashed)
    exit_info     TEXT,                     -- ExitInfo JSON; NULL when no process was launched
    summary       TEXT NOT NULL,
    started_at    TEXT NOT NULL,
    finished_at   TEXT NOT NULL
);
CREATE INDEX idx_test_runs_task ON test_runs(task_id);
CREATE INDEX idx_test_runs_scenario ON test_runs(scenario_id, started_at);
CREATE INDEX idx_test_runs_employee ON test_runs(employee_id);

CREATE TABLE test_step_results (
    run_id      TEXT NOT NULL REFERENCES test_runs(id) ON DELETE CASCADE,
    step_index  INTEGER NOT NULL,
    name        TEXT NOT NULL,
    action      TEXT NOT NULL,              -- StepAction JSON
    expected    TEXT NOT NULL,
    actual      TEXT NOT NULL,
    outcome     TEXT NOT NULL CHECK (outcome IN ('passed', 'failed', 'error', 'skipped')),
    duration_ms INTEGER NOT NULL,
    error       TEXT,
    evidence    TEXT NOT NULL,              -- JSON array of test_evidence ids
    PRIMARY KEY (run_id, step_index)
);

-- value NULL means "not measured" (detail says why); it is never a zero.
CREATE TABLE test_measurements (
    run_id     TEXT NOT NULL REFERENCES test_runs(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    step_index INTEGER,
    name       TEXT NOT NULL,
    value      REAL,
    unit       TEXT NOT NULL,
    detail     TEXT,
    PRIMARY KEY (run_id, seq)
);

-- Files attached to a run. The bytes stay on disk; sha256 pins their content.
CREATE TABLE test_evidence (
    id         TEXT PRIMARY KEY NOT NULL,
    run_id     TEXT NOT NULL REFERENCES test_runs(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    step_index INTEGER,
    kind       TEXT NOT NULL,               -- screenshot | log | output | diff | other
    label      TEXT NOT NULL,
    path       TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_test_evidence_run ON test_evidence(run_id, seq);

CREATE TABLE bug_reports (
    id                 TEXT PRIMARY KEY NOT NULL,
    run_id             TEXT NOT NULL REFERENCES test_runs(id),
    found_by           TEXT NOT NULL,       -- TestKind of the finding run
    title              TEXT NOT NULL,
    severity           TEXT NOT NULL,       -- low | medium | high | critical
    status             TEXT NOT NULL,       -- open | verified | reopened | closed
    steps_to_reproduce TEXT NOT NULL,       -- JSON array of strings
    expected           TEXT NOT NULL,
    actual             TEXT NOT NULL,
    evidence           TEXT NOT NULL,       -- JSON array of test_evidence ids
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);
CREATE INDEX idx_bug_reports_run ON bug_reports(run_id);
CREATE INDEX idx_bug_reports_status ON bug_reports(status);

-- Re-test linkage: a later real-execution run verified or reopened a bug.
CREATE TABLE bug_retests (
    bug_id     TEXT NOT NULL REFERENCES bug_reports(id) ON DELETE CASCADE,
    run_id     TEXT NOT NULL REFERENCES test_runs(id),
    outcome    TEXT NOT NULL,               -- verified | reopened
    created_at TEXT NOT NULL,
    PRIMARY KEY (bug_id, run_id)
);
