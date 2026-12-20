-- "Run after another automation succeeds" and counted retries
-- (aai-automation after.rs, gate_store.rs). Only new tables and one index.

-- One row per automation that runs after another one instead of on its own
-- trigger. Only runs that succeed after `since` start it.
CREATE TABLE automation_after (
    workflow_id        TEXT PRIMARY KEY NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    after_workflow_id  TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    since              TEXT NOT NULL,
    CHECK (workflow_id <> after_workflow_id)
);
CREATE INDEX idx_automation_after_source ON automation_after(after_workflow_id);

-- Successful runs the follower has already reacted to, whether it started or
-- was refused by a cap, so a restart neither repeats nor loses one.
CREATE TABLE automation_after_handled (
    workflow_id    TEXT NOT NULL REFERENCES automation_workflows(id) ON DELETE CASCADE,
    source_run_id  TEXT NOT NULL REFERENCES automation_runs(id) ON DELETE CASCADE,
    handled_at     TEXT NOT NULL,
    PRIMARY KEY (workflow_id, source_run_id)
);
CREATE INDEX idx_automation_after_handled_at ON automation_after_handled(handled_at);
CREATE INDEX idx_automation_runs_finished ON automation_runs(workflow_id, status, finished_at);

-- Automatic retries of steps that may use a model. Each one counts like one
-- more model run against the daily caps (see automation_model_runs).
CREATE TABLE automation_model_retries (
    run_id       TEXT NOT NULL REFERENCES automation_runs(id) ON DELETE CASCADE,
    step_id      TEXT NOT NULL,
    attempt      INTEGER NOT NULL,
    workflow_id  TEXT NOT NULL,
    company_id   TEXT,
    started_at   TEXT NOT NULL,
    PRIMARY KEY (run_id, step_id, attempt)
);
CREATE INDEX idx_automation_model_retries_workflow ON automation_model_retries(workflow_id, started_at);
CREATE INDEX idx_automation_model_retries_company ON automation_model_retries(company_id, started_at);
