-- Scoped pause, wake rules and quiet-run thresholds (owned by the aai-org crate).
--
-- A pause holds new work for one employee, one department (and every
-- department below it) or one whole company. It is separate from the global
-- emergency stop and from employment status: pausing changes no task, run or
-- status, so resuming continues exactly where work stopped. One row per pause;
-- resuming closes the row (resumed_* columns) instead of deleting it, so the
-- table is also the pause history.

CREATE TABLE org_pauses (
    id                 TEXT PRIMARY KEY NOT NULL,
    company_id         TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    scope_kind         TEXT NOT NULL CHECK (scope_kind IN ('company', 'department', 'employee')),
    -- The company, department or employee id (no foreign key: polymorphic;
    -- the triggers below remove rows of deleted departments and employees).
    scope_id           TEXT NOT NULL,
    reason             TEXT NOT NULL,
    paused_by_user     TEXT NOT NULL,
    paused_by_session  TEXT NOT NULL,
    paused_at          TEXT NOT NULL,
    resumed_by_user    TEXT,
    resumed_by_session TEXT,
    resumed_at         TEXT,
    resume_note        TEXT NOT NULL DEFAULT '',
    CHECK (scope_kind <> 'company' OR scope_id = company_id),
    CHECK ((resumed_at IS NULL) = (resumed_by_user IS NULL)),
    CHECK ((resumed_at IS NULL) = (resumed_by_session IS NULL))
);

-- At most one active pause per scope, and the lookup path of the worker's
-- "am I paused?" check (scope_kind, scope_id among active rows).
CREATE UNIQUE INDEX idx_org_pauses_active
    ON org_pauses(scope_kind, scope_id)
    WHERE resumed_at IS NULL;

-- Company screens: active pauses and history, newest first.
CREATE INDEX idx_org_pauses_company ON org_pauses(company_id, paused_at);

CREATE TRIGGER org_pauses_employee_deleted AFTER DELETE ON employees
BEGIN
    DELETE FROM org_pauses WHERE scope_kind = 'employee' AND scope_id = OLD.id;
END;

CREATE TRIGGER org_pauses_department_deleted AFTER DELETE ON departments
BEGIN
    DELETE FROM org_pauses WHERE scope_kind = 'department' AND scope_id = OLD.id;
END;

-- Per-employee wake rules. No row means the defaults (timer off, see
-- aai_org::WakeRules::default), so existing employees need no backfill.
CREATE TABLE employee_wake_rules (
    employee_id             TEXT PRIMARY KEY NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    timer_enabled           INTEGER NOT NULL DEFAULT 0 CHECK (timer_enabled IN (0, 1)),
    timer_interval_minutes  INTEGER NOT NULL CHECK (timer_interval_minutes > 0),
    cooldown_seconds        INTEGER NOT NULL CHECK (cooldown_seconds >= 0),
    max_concurrent_runs     INTEGER NOT NULL CHECK (max_concurrent_runs > 0),
    updated_by_user         TEXT NOT NULL,
    updated_at              TEXT NOT NULL
);

-- Per-company quiet-run thresholds ("no progress for N minutes"). Display
-- only. No row means the defaults (aai_org::QuietThresholds::default).
CREATE TABLE company_quiet_thresholds (
    company_id       TEXT PRIMARY KEY NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    amber_minutes    INTEGER NOT NULL CHECK (amber_minutes > 0),
    red_minutes      INTEGER NOT NULL CHECK (red_minutes > amber_minutes),
    updated_by_user  TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
