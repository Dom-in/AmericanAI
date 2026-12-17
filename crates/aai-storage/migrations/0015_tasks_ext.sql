-- Task management extensions (owned by aai-tasks). Additive only: new tables,
-- new nullable/defaulted columns on `tasks`, and indexes. Depends on nothing
-- beyond 0001_foundation and 0003_tasks.

-- Roadmap milestones. `reached_at` is set when every non-cancelled task of the
-- milestone is completed and cleared again if open work is added afterwards;
-- `first_reached_at` and `reach_count` keep the history of that.
CREATE TABLE task_milestones (
    id               TEXT PRIMARY KEY NOT NULL,
    company_id       TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    project_id       TEXT REFERENCES projects(id) ON DELETE CASCADE,
    name             TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    due_date         TEXT,
    phase            TEXT,                       -- free label, e.g. "Phase 3"
    sort_order       INTEGER NOT NULL DEFAULT 0,
    reached_at       TEXT,
    first_reached_at TEXT,
    reach_count      INTEGER NOT NULL DEFAULT 0,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
CREATE INDEX idx_task_milestones_company ON task_milestones(company_id, sort_order);
CREATE INDEX idx_task_milestones_project ON task_milestones(project_id);

-- Company-defined Kanban columns. Each maps onto one core task status, which
-- remains the source of truth for every rule.
CREATE TABLE task_custom_statuses (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    colour      TEXT NOT NULL DEFAULT '',
    maps_to     TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL,
    UNIQUE (company_id, name)
);

ALTER TABLE tasks ADD COLUMN milestone_id TEXT REFERENCES task_milestones(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD COLUMN category TEXT NOT NULL DEFAULT 'other';
ALTER TABLE tasks ADD COLUMN phase TEXT;
ALTER TABLE tasks ADD COLUMN custom_status_id TEXT REFERENCES task_custom_statuses(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD COLUMN responsible_manager_id TEXT REFERENCES employees(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD COLUMN progress_note TEXT;          -- JSON, self-reported
-- Time tracking, from recorded status changes only. All three stay NULL/0 for
-- work done before this migration: unknown time is not invented.
ALTER TABLE tasks ADD COLUMN started_at TEXT;
ALTER TABLE tasks ADD COLUMN status_changed_at TEXT;
ALTER TABLE tasks ADD COLUMN active_micros INTEGER NOT NULL DEFAULT 0;
-- Manual ordering within a company (lower first), in gaps of 1024.
ALTER TABLE tasks ADD COLUMN rank INTEGER NOT NULL DEFAULT 0;
-- JSON memory of a paused task: status to return to, scope, actor, reason.
ALTER TABLE tasks ADD COLUMN pause TEXT;

-- Existing tasks keep their creation order as their initial manual order.
UPDATE tasks SET rank = 1024 * (
    SELECT COUNT(*) FROM tasks AS earlier
    WHERE earlier.company_id = tasks.company_id
      AND (earlier.created_at < tasks.created_at
           OR (earlier.created_at = tasks.created_at AND earlier.id <= tasks.id))
);

CREATE INDEX idx_tasks_milestone ON tasks(milestone_id);
CREATE INDEX idx_tasks_company_rank ON tasks(company_id, rank);
CREATE INDEX idx_tasks_manager ON tasks(responsible_manager_id);

-- One row per status change that actually happened, cascaded side effects
-- included. `from_status` is NULL for the row written at creation.
-- `actor` is JSON ({"kind":"owner"} | {"kind":"employee","id":"..."} | {"kind":"system"}).
CREATE TABLE task_status_history (
    seq              INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id          TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    company_id       TEXT NOT NULL,
    from_status      TEXT,
    to_status        TEXT NOT NULL,
    at               TEXT NOT NULL,
    actor            TEXT NOT NULL,
    reason           TEXT,
    cause            TEXT NOT NULL,
    failure_category TEXT
);
CREATE INDEX idx_task_history_task ON task_status_history(task_id, seq);
CREATE INDEX idx_task_history_company_at ON task_status_history(company_id, at);

-- Files, commits, pull requests, URLs and runs related to a task.
CREATE TABLE task_links (
    id          TEXT PRIMARY KEY NOT NULL,
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    reference   TEXT NOT NULL,
    title       TEXT NOT NULL DEFAULT '',
    added_by    TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (task_id, kind, reference)
);
CREATE INDEX idx_task_links_task ON task_links(task_id);

-- Authorised decisions to let a task start despite an incomplete dependency.
-- The edge itself stays in task_dependencies; removing it removes the override.
CREATE TABLE task_dependency_overrides (
    task_id        TEXT NOT NULL,
    depends_on_id  TEXT NOT NULL,
    actor          TEXT NOT NULL,
    justification  TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    PRIMARY KEY (task_id, depends_on_id),
    FOREIGN KEY (task_id, depends_on_id)
        REFERENCES task_dependencies(task_id, depends_on_id) ON DELETE CASCADE
);

CREATE TABLE task_saved_views (
    id          TEXT PRIMARY KEY NOT NULL,
    company_id  TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    filter      TEXT NOT NULL DEFAULT '{}',
    sort        TEXT NOT NULL DEFAULT '{}',
    layout      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (company_id, name)
);

-- Lets a task's timeline find the durable events that mention it (agent
-- runtime events carry `task_id` in their payload). The CASE guard keeps a
-- row with a malformed payload from failing the index or the query; queries
-- must use the identical expression.
CREATE INDEX IF NOT EXISTS idx_events_payload_task
    ON events (CASE WHEN json_valid(payload) THEN json_extract(payload, '$.task_id') END);
