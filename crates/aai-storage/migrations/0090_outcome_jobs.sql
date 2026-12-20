-- "Own this result" (aai-app src/outcomes). One employee is given a result
-- to reach, with a deadline, a spending limit, actions it must ask about and
-- a check-in rhythm. The work itself is an ordinary task (task_id) and its
-- subtasks; what counts as done is that task's acceptance evidence.
--
-- Nothing here grants a permission: must_ask can only add a question.
CREATE TABLE outcome_jobs (
    id                TEXT PRIMARY KEY NOT NULL,
    company_id        TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id       TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    result            TEXT NOT NULL,
    details           TEXT NOT NULL,
    criteria          TEXT NOT NULL,      -- JSON array of strings: the proof of done
    deadline          TEXT NOT NULL,
    cap_micros        INTEGER NOT NULL CHECK (cap_micros > 0),  -- millionths of a US dollar
    must_ask          TEXT NOT NULL,      -- JSON array of action kinds
    check_in_hours    INTEGER CHECK (check_in_hours IS NULL OR check_in_hours > 0),
    plan_first        INTEGER NOT NULL CHECK (plan_first IN (0, 1)),
    status            TEXT NOT NULL CHECK (status IN ('draft', 'active', 'paused', 'done', 'stopped')),
    task_id           TEXT UNIQUE REFERENCES tasks(id) ON DELETE SET NULL,
    next_check_in_at  TEXT,
    deadline_noted_at TEXT,               -- the owner was told the deadline passed
    limit_hit         TEXT,               -- why a model call was refused last; cleared by new limits
    created_by        TEXT NOT NULL,
    created_at        TEXT NOT NULL,
    started_at        TEXT,
    ended_at          TEXT
);
CREATE INDEX idx_outcome_jobs_company ON outcome_jobs(company_id, created_at DESC);

-- What was true at each check-in, read from the records (no model call).
CREATE TABLE outcome_check_ins (
    id                TEXT PRIMARY KEY NOT NULL,
    job_id            TEXT NOT NULL REFERENCES outcome_jobs(id) ON DELETE CASCADE,
    at                TEXT NOT NULL,
    kind              TEXT NOT NULL CHECK (kind IN ('routine', 'deadline', 'done')),
    met               INTEGER NOT NULL,
    total             INTEGER NOT NULL,
    spent_micros      INTEGER NOT NULL,
    unpriced_requests INTEGER NOT NULL,
    open_tasks        INTEGER NOT NULL,
    waiting_approvals INTEGER NOT NULL
);
CREATE INDEX idx_outcome_check_ins_job ON outcome_check_ins(job_id, at DESC);
