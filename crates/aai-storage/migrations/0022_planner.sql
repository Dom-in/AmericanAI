-- Planning loop (owned by aai-planner). New tables only; depends on nothing
-- beyond 0001_foundation. Project, task and employee ids are stored as plain
-- text without foreign keys: the planner reaches those subsystems only through
-- traits and must keep its history even when the work it created is deleted.

-- One objective being turned into a plan. `request` is the JSON the session was
-- started with (requester, extra context); `pending_input` is the revision input
-- being worked on, kept so an interrupted draft can be resumed.
CREATE TABLE planner_sessions (
    id             TEXT PRIMARY KEY NOT NULL,
    company_id     TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    objective      TEXT NOT NULL,
    status         TEXT NOT NULL,              -- drafting | needs_answers | awaiting_approval | approved | applied | rejected | failed
    request        TEXT NOT NULL,              -- JSON
    pending_input  TEXT,                       -- JSON, present only while a revision is being drafted
    answers        TEXT NOT NULL DEFAULT '{}', -- JSON object: open-question key -> owner's answer
    failure_reason TEXT,
    approval       TEXT,                       -- JSON: who approved or rejected, when, which revision
    project_id     TEXT,                       -- set once the plan has been applied
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_planner_sessions_company ON planner_sessions(company_id, created_at);

-- Every accepted revision of a session's plan, in full. Append-only.
CREATE TABLE planner_revisions (
    session_id  TEXT NOT NULL REFERENCES planner_sessions(id) ON DELETE CASCADE,
    number      INTEGER NOT NULL,              -- 1-based
    plan        TEXT NOT NULL,                 -- JSON Plan
    critique    TEXT NOT NULL,                 -- JSON CritiqueOutcome
    produced_by TEXT NOT NULL,                 -- JSON Producer
    model       TEXT,                          -- model id the provider reported
    attempts    INTEGER NOT NULL,              -- model calls needed to get a valid plan
    warnings    TEXT NOT NULL DEFAULT '[]',    -- JSON validation warnings
    notes       TEXT NOT NULL DEFAULT '[]',    -- JSON context notes (truncations)
    created_at  TEXT NOT NULL,
    PRIMARY KEY (session_id, number)
);

-- Re-planning proposals for blocked or failed tasks.
CREATE TABLE planner_replans (
    id             TEXT PRIMARY KEY NOT NULL,
    company_id     TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    task_id        TEXT NOT NULL,
    status         TEXT NOT NULL,              -- proposed | approved | applied | rejected | failed
    request        TEXT NOT NULL,              -- JSON ReplanRequest
    proposal       TEXT,                       -- JSON Replan; NULL when no valid proposal was produced
    fingerprint    TEXT,                       -- canonical form of the proposal, for repeat detection
    warnings       TEXT NOT NULL DEFAULT '[]',
    model          TEXT,
    attempts       INTEGER NOT NULL DEFAULT 0,
    failure_reason TEXT,
    approval       TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_planner_replans_task ON planner_replans(task_id, created_at);

-- What applying a session or a replan has created or done so far: the
-- key -> created-id map that makes applying resumable without duplicates.
CREATE TABLE planner_applied_items (
    scope      TEXT NOT NULL,                  -- session | replan
    scope_id   TEXT NOT NULL,
    item_kind  TEXT NOT NULL,                  -- project | milestone | task | step
    item_key   TEXT NOT NULL,
    created_id TEXT NOT NULL,                  -- id returned by the sink ('done' for steps)
    created_at TEXT NOT NULL,
    PRIMARY KEY (scope, scope_id, item_kind, item_key)
);
