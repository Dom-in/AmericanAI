-- Automation engine (aai-automation): workflow definitions, schedules, durable runs.
-- Ids are UUIDv7 TEXT; timestamps are RFC3339 TEXT (UTC, fixed width, so they
-- compare correctly as strings). JSON columns are owned by the Rust types.

-- Current state of each workflow. `definition` is the full current definition;
-- every version ever saved is kept in automation_workflow_versions.
-- Deleting is soft (deleted_at) so run history keeps pointing at something.
CREATE TABLE automation_workflows (
    id             TEXT PRIMARY KEY NOT NULL,
    company_id     TEXT REFERENCES companies(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    enabled        INTEGER NOT NULL DEFAULT 1,
    trigger_kind   TEXT NOT NULL,             -- schedule | event | webhook | manual
    webhook_token  TEXT,                      -- only for webhook triggers
    version        INTEGER NOT NULL,
    definition     TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    deleted_at     TEXT
);
CREATE INDEX idx_automation_workflows_company ON automation_workflows(company_id);
CREATE INDEX idx_automation_workflows_trigger ON automation_workflows(trigger_kind, enabled);
CREATE UNIQUE INDEX idx_automation_workflows_token ON automation_workflows(webhook_token) WHERE webhook_token IS NOT NULL;

-- Immutable snapshots: a run records (workflow_id, version) and is always
-- executed and displayed against exactly that definition.
CREATE TABLE automation_workflow_versions (
    workflow_id  TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    version      INTEGER NOT NULL,
    definition   TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    PRIMARY KEY (workflow_id, version)
);

-- Persisted schedule cursor, so a restart neither double-fires nor silently skips.
CREATE TABLE automation_schedules (
    workflow_id    TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    next_fire_at   TEXT NOT NULL,
    last_fired_at  TEXT,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_automation_schedules_next ON automation_schedules(next_fire_at);

CREATE TABLE automation_runs (
    id                TEXT PRIMARY KEY NOT NULL,
    workflow_id       TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    workflow_version  INTEGER NOT NULL,
    company_id        TEXT,
    trigger_kind      TEXT NOT NULL,
    trigger           TEXT NOT NULL,          -- TriggerInfo JSON
    status            TEXT NOT NULL,
    current_step      TEXT,
    wake_at           TEXT,                   -- next retry / delay end / wait timeout
    error             TEXT,
    failed_step       TEXT,
    steps_started     INTEGER NOT NULL DEFAULT 0,
    attempts          INTEGER NOT NULL DEFAULT 0,
    created_at        TEXT NOT NULL,
    started_at        TEXT,
    finished_at       TEXT
);
CREATE INDEX idx_automation_runs_workflow ON automation_runs(workflow_id, created_at DESC);
CREATE INDEX idx_automation_runs_status ON automation_runs(status, wake_at);
CREATE INDEX idx_automation_runs_created ON automation_runs(created_at DESC);

-- One row per step per run (steps run at most once per run; the graph is acyclic).
-- Written before a step starts and again when it ends.
CREATE TABLE automation_step_runs (
    run_id         TEXT NOT NULL REFERENCES automation_runs(id) ON DELETE CASCADE,
    step_id        TEXT NOT NULL,
    seq            INTEGER NOT NULL,
    status         TEXT NOT NULL,
    attempts       INTEGER NOT NULL DEFAULT 0,
    interruptions  INTEGER NOT NULL DEFAULT 0,
    input          TEXT,
    output         TEXT,
    error          TEXT,
    approval       TEXT,                      -- ApprovalState JSON
    wake_at        TEXT,
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    PRIMARY KEY (run_id, step_id)
);

-- An event triggers a given workflow at most once, across restarts.
CREATE TABLE automation_event_dedup (
    workflow_id  TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    event_id     TEXT NOT NULL,
    seen_at      TEXT NOT NULL,
    PRIMARY KEY (workflow_id, event_id)
);
CREATE INDEX idx_automation_event_dedup_seen ON automation_event_dedup(seen_at);

-- Webhook replay protection: signatures / delivery ids already accepted.
CREATE TABLE automation_webhook_seen (
    workflow_id  TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    replay_key   TEXT NOT NULL,
    seen_at      TEXT NOT NULL,
    PRIMARY KEY (workflow_id, replay_key)
);
CREATE INDEX idx_automation_webhook_seen_seen ON automation_webhook_seen(seen_at);
