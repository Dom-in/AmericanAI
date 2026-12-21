-- "Only when something changed" and a model of its own for an automation.
-- Timestamps are RFC3339 TEXT (UTC, fixed width); ids are UUIDv7 TEXT.
-- Only new tables. An automation without rows here works exactly as before.

-- The text of the last look at a watched page, file or folder (secrets
-- removed), so the next look can say what changed. The check's own state
-- (automation_check_state.cursor) refers to it by hash. Looks nothing refers
-- to any more are deleted by the check itself.
CREATE TABLE automation_check_snapshots (
    workflow_id  TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    hash         TEXT NOT NULL,
    content      TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    PRIMARY KEY (workflow_id, hash)
);

-- The model the owner chose for the work one automation starts.
-- No row: the employee's usual model. The names are kept so the app can still
-- say which model was meant when its account is gone.
CREATE TABLE automation_models (
    workflow_id   TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    account_id    TEXT NOT NULL,
    model_id      TEXT NOT NULL,
    account_name  TEXT NOT NULL,
    model_name    TEXT NOT NULL,
    cost_class    TEXT NOT NULL,     -- JSON: what it cost when it was chosen
    updated_at    TEXT NOT NULL,
    -- Since when another model does the work, or none can; NULL while the
    -- chosen one is used. The owner is told once each time this begins.
    away_since    TEXT,
    away_why      TEXT,
    away_model    TEXT               -- the model used instead; NULL: the work waits
);
