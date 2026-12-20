-- Suggested work: an employee that finished a task may suggest the next one.
--
-- * assistant_staff_proposals gains the kind `add_task` and the drafter
--   `employee`. SQLite cannot change a CHECK in place, so the table is
--   rebuilt with the same columns and indexes; nothing refers to it.
-- * suggested_work_settings: the owner's switch per company. No row means
--   off: a company never asks its employees for ideas until the owner turns
--   it on.
-- * suggested_work_checks: one row per question put to an employee's model,
--   written before the call. It is the daily limit's counter (a restart
--   cannot reset it) and what stops a finished task from being asked about twice.

CREATE TABLE assistant_staff_proposals_new (
    id               TEXT PRIMARY KEY,
    company_id       TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('hire_employee', 'change_instructions', 'add_automation', 'raise_budget', 'add_task')),
    -- One line written by code from the validated action.
    summary          TEXT NOT NULL,
    -- JSON of the typed action (aai-assistant `StaffAction`).
    action           TEXT NOT NULL,
    -- Same target and change: at most one pending proposal (index below).
    dedupe_key       TEXT NOT NULL,
    -- Why: untrusted text when reason_source = 'model'.
    reason           TEXT NOT NULL,
    reason_source    TEXT NOT NULL CHECK (reason_source IN ('model', 'owner', 'system')),
    drafted_by       TEXT NOT NULL CHECK (drafted_by IN ('assistant', 'owner', 'system', 'employee')),
    status           TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'rejected', 'expired')),
    created_at       TEXT NOT NULL,
    expires_at       TEXT NOT NULL,
    decided_at       TEXT,
    -- The human user who accepted or rejected it.
    decided_by_user  TEXT,
    decision_note    TEXT,
    -- What happened when the app carried out an accepted proposal.
    applied_at       TEXT,
    apply_result     TEXT CHECK (apply_result IN ('applied', 'failed')),
    apply_note       TEXT
);
INSERT INTO assistant_staff_proposals_new (id, company_id, kind, summary, action, dedupe_key, reason,
    reason_source, drafted_by, status, created_at, expires_at, decided_at, decided_by_user, decision_note,
    applied_at, apply_result, apply_note)
SELECT id, company_id, kind, summary, action, dedupe_key, reason,
    reason_source, drafted_by, status, created_at, expires_at, decided_at, decided_by_user, decision_note,
    applied_at, apply_result, apply_note
FROM assistant_staff_proposals;
DROP TABLE assistant_staff_proposals;
ALTER TABLE assistant_staff_proposals_new RENAME TO assistant_staff_proposals;
CREATE UNIQUE INDEX idx_assistant_staff_proposals_pending ON assistant_staff_proposals(company_id, dedupe_key)
    WHERE status = 'pending';
CREATE INDEX idx_assistant_staff_proposals_status ON assistant_staff_proposals(status, created_at);
CREATE INDEX idx_assistant_staff_proposals_company ON assistant_staff_proposals(company_id, status, created_at);

CREATE TABLE suggested_work_settings (
    company_id   TEXT PRIMARY KEY REFERENCES companies(id) ON DELETE CASCADE,
    enabled      INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    -- Questions per company in a rolling day.
    daily_limit  INTEGER NOT NULL CHECK (daily_limit BETWEEN 1 AND 10),
    -- When it was last switched on: tasks finished before that are not asked about.
    enabled_at   TEXT,
    updated_at   TEXT NOT NULL
);

CREATE TABLE suggested_work_checks (
    id           TEXT PRIMARY KEY,
    company_id   TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id  TEXT REFERENCES employees(id) ON DELETE SET NULL,
    -- The finished task. No foreign key: deleting the task must not give the
    -- day's question back.
    task_id      TEXT NOT NULL UNIQUE,
    outcome      TEXT NOT NULL CHECK (outcome IN ('asking', 'suggested', 'nothing', 'dropped', 'blocked', 'failed')),
    -- Why, when there is something to say. Plain text.
    detail       TEXT,
    model_id     TEXT,
    created_at   TEXT NOT NULL
);
CREATE INDEX idx_suggested_work_checks_company ON suggested_work_checks(company_id, created_at);
