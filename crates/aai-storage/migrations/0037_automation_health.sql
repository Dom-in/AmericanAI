-- Automation health, cheap pre-checks and daily model-run caps (aai-automation).
-- Timestamps are RFC3339 TEXT (UTC, fixed width); ids are UUIDv7 TEXT.
-- Only new tables: nothing in 0014_automation.sql changes.

-- One row per automation that has finished, failed or been held at least once.
CREATE TABLE automation_health (
    workflow_id       TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    failure_streak    INTEGER NOT NULL DEFAULT 0,   -- failed runs in a row; a success resets it
    last_success_at   TEXT,
    last_failure_at   TEXT,
    last_error        TEXT,
    last_skip_at      TEXT,                         -- trigger held (cap reached, check backing off)
    last_skip_reason  TEXT,
    updated_at        TEXT NOT NULL
);

-- Repeated failures with the same normalised error are one incident.
-- A success resolves every open incident of the automation; a person may
-- acknowledge one ("I know") without it being resolved.
CREATE TABLE automation_incidents (
    id                     TEXT PRIMARY KEY NOT NULL,
    workflow_id            TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    fingerprint            TEXT NOT NULL,           -- hash of step + normalised error
    signature              TEXT NOT NULL,           -- the normalised error, for display
    failed_step            TEXT,
    last_error             TEXT NOT NULL,
    occurrences            INTEGER NOT NULL,
    occurrences_at_ack     INTEGER,
    first_seen_at          TEXT NOT NULL,
    last_seen_at           TEXT NOT NULL,
    last_run_id            TEXT,
    acknowledged_at        TEXT,
    acknowledged_by        TEXT,
    resolved_at            TEXT
);
-- At most one open incident per automation and fingerprint.
CREATE UNIQUE INDEX idx_automation_incidents_open
    ON automation_incidents(workflow_id, fingerprint) WHERE resolved_at IS NULL;
CREATE INDEX idx_automation_incidents_workflow
    ON automation_incidents(workflow_id, resolved_at, last_seen_at);

-- Pre-check state: the committed cursor and the failure backoff.
CREATE TABLE automation_check_state (
    workflow_id           TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    cursor                TEXT,                     -- JSON, committed when a run succeeds
    cursor_checked_at     TEXT,                     -- when the check that produced it ran
    consecutive_failures  INTEGER NOT NULL DEFAULT 0,
    backoff_until         TEXT,
    last_checked_at       TEXT,
    last_outcome          TEXT,                     -- found | nothing_new | failed
    last_error            TEXT,
    updated_at            TEXT NOT NULL
);

-- Ledger of model runs (runs that passed their pre-check and went on to their
-- steps), counted per calendar day for the daily caps.
CREATE TABLE automation_model_runs (
    run_id       TEXT PRIMARY KEY NOT NULL REFERENCES automation_runs(id) ON DELETE CASCADE,
    workflow_id  TEXT NOT NULL,
    company_id   TEXT,
    started_at   TEXT NOT NULL
);
CREATE INDEX idx_automation_model_runs_workflow ON automation_model_runs(workflow_id, started_at);
CREATE INDEX idx_automation_model_runs_company ON automation_model_runs(company_id, started_at);

-- Per-company daily cap on model runs across all its automations.
-- No row: the engine default applies. A row with NULL: explicitly unlimited.
CREATE TABLE automation_company_limits (
    company_id               TEXT PRIMARY KEY NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    max_model_runs_per_day   INTEGER,
    updated_at               TEXT NOT NULL
);
