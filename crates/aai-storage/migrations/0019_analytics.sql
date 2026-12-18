-- Analytics and reports (owned by aai-analytics).
--
-- The crate computes every figure from tables owned by other crates and
-- stores only three things of its own: saved report definitions, immutable
-- report snapshots, and schedule metadata for recurring reports. The rest of
-- this file adds indexes its read queries need on existing tables.
--
-- Company / definition ids on snapshots are loose references (no foreign
-- keys): a stored report must outlive the things it describes.

CREATE TABLE analytics_report_definitions (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT,                      -- NULL: not tied to one company
    name        TEXT NOT NULL,
    definition  TEXT NOT NULL,             -- ReportDefinition JSON
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX idx_analytics_definitions_company ON analytics_report_definitions(company_id, name);

-- A report exactly as it was generated: the definition it was built from and
-- all the data, in one JSON document. Rows are never updated (enforced below),
-- so an old report cannot change when the underlying data changes.
CREATE TABLE analytics_report_snapshots (
    id             TEXT PRIMARY KEY NOT NULL,
    definition_id  TEXT,
    company_id     TEXT,
    title          TEXT NOT NULL,
    range_start    TEXT NOT NULL,
    range_end      TEXT NOT NULL,
    generated_at   TEXT NOT NULL,
    report         TEXT NOT NULL,          -- Report JSON (definition + sections + notes)
    created_at     TEXT NOT NULL
);
CREATE INDEX idx_analytics_snapshots_company ON analytics_report_snapshots(company_id, generated_at DESC);
CREATE INDEX idx_analytics_snapshots_definition ON analytics_report_snapshots(definition_id, generated_at DESC);

CREATE TRIGGER analytics_report_snapshots_immutable
BEFORE UPDATE ON analytics_report_snapshots
BEGIN
    SELECT RAISE(ABORT, 'report snapshots are immutable');
END;

-- When a saved report should be generated again. Metadata only: the
-- automation layer asks which schedules are due and reports back.
CREATE TABLE analytics_report_schedules (
    id                TEXT PRIMARY KEY NOT NULL,
    definition_id     TEXT NOT NULL REFERENCES analytics_report_definitions(id) ON DELETE CASCADE,
    cadence           TEXT NOT NULL,       -- Cadence JSON (daily | weekly | monthly, local time of day)
    enabled           INTEGER NOT NULL DEFAULT 1,
    next_run_at       TEXT NOT NULL,
    last_run_at       TEXT,
    last_snapshot_id  TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE INDEX idx_analytics_schedules_due ON analytics_report_schedules(enabled, next_run_at);
CREATE INDEX idx_analytics_schedules_definition ON analytics_report_schedules(definition_id);

-- Indexes for analytics read queries on existing tables.
CREATE INDEX IF NOT EXISTS idx_analytics_usage_task ON model_usage(task_id);
CREATE INDEX IF NOT EXISTS idx_analytics_usage_employee ON model_usage(employee_id, at);
CREATE INDEX IF NOT EXISTS idx_analytics_events_kind_at ON events(kind, at);
CREATE INDEX IF NOT EXISTS idx_analytics_tasks_completed ON tasks(completed_at);
CREATE INDEX IF NOT EXISTS idx_analytics_task_history_to ON task_status_history(to_status, at);
CREATE INDEX IF NOT EXISTS idx_analytics_runs_created ON agent_runs(created_at);
CREATE INDEX IF NOT EXISTS idx_analytics_runs_company ON agent_runs(company_id, finished_at);
CREATE INDEX IF NOT EXISTS idx_analytics_tool_exec_started ON tool_executions(started_at);
CREATE INDEX IF NOT EXISTS idx_analytics_tool_audit_at ON tool_audit(at);
CREATE INDEX IF NOT EXISTS idx_analytics_handovers_at ON handovers(at);
