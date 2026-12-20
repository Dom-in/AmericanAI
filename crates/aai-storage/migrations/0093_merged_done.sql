-- "Done" waits for the merge: a task with a pull request is completed only
-- when the pull request was merged on the hosting service (git_trace.pr_state,
-- written from the service's answers, never from a model).

-- The owner's choice per project. No row means the default: wait for the merge.
CREATE TABLE project_merge_rules (
    project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    required   INTEGER NOT NULL CHECK (required IN (0, 1)),
    updated_at TEXT NOT NULL
);

-- Tasks that met every other condition for completion and only wait for the
-- merge. Valid while the task is still in the review it was accepted in:
-- review_since must equal tasks.status_changed_at.
CREATE TABLE task_merge_waits (
    task_id      TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    review_since TEXT NOT NULL,
    accepted_by  TEXT NOT NULL,   -- JSON actor: owner, system, or an employee
    created_at   TEXT NOT NULL
);

-- When each pull request was last looked at, and when to look again.
CREATE TABLE git_pr_checks (
    trace_id           TEXT PRIMARY KEY NOT NULL REFERENCES git_trace(id) ON DELETE CASCADE,
    last_checked_at    TEXT,
    next_check_at      TEXT NOT NULL,
    consecutive_errors INTEGER NOT NULL DEFAULT 0,
    last_error         TEXT
);
