-- "Ask me when one run of this automation would exceed $X" (aai-automation
-- cost_check.rs). One row per automation that has a per-run cost limit; no
-- row means no limit. The limit is in whole micro-dollars. A run whose
-- estimate is above the limit, or that has no estimate, waits for an
-- approval; nothing here approves anything.
CREATE TABLE automation_cost_checks (
    workflow_id   TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    limit_micros  INTEGER NOT NULL CHECK (limit_micros > 0),
    updated_at    TEXT NOT NULL
);
