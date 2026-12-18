-- Budgets that stop spending (crate aai-budget).
--
-- Spend itself is not stored here: it is read from `model_usage` (one row per
-- model request the gateway made, cost NULL when the price is unknown). These
-- tables hold the caps, a per-company setting for unpriced usage, holds for
-- runs in progress, and the incidents raised when a cap stops work.

-- A limit for one company (employee_id NULL) or one employee of it.
-- metric 'money': amount is in minor units of `currency` (cents for USD).
-- metric 'tokens': amount is input + output tokens; currency is NULL.
CREATE TABLE budget_caps (
    id           TEXT PRIMARY KEY NOT NULL,
    company_id   TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id  TEXT REFERENCES employees(id) ON DELETE CASCADE,
    period       TEXT NOT NULL CHECK (period IN ('daily', 'monthly')),
    metric       TEXT NOT NULL CHECK (metric IN ('money', 'tokens')),
    amount       INTEGER NOT NULL CHECK (amount >= 0),
    currency     TEXT CHECK (currency IS NULL OR length(currency) = 3),
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    updated_by   TEXT NOT NULL,
    CHECK ((metric = 'money') = (currency IS NOT NULL))
);
CREATE UNIQUE INDEX idx_budget_caps_scope
    ON budget_caps(company_id, COALESCE(employee_id, ''), period, metric);

-- Per-company budget settings. No row means the defaults (unpriced blocked).
CREATE TABLE budget_settings (
    company_id      TEXT PRIMARY KEY NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    allow_unpriced  INTEGER NOT NULL CHECK (allow_unpriced IN (0, 1)),
    updated_at      TEXT NOT NULL,
    updated_by      TEXT NOT NULL
);

-- A hold on budget for a run in progress. Counts against caps while open and
-- not expired; settling closes it (actual figures kept for comparison only:
-- the spend that counts is always `model_usage`).
CREATE TABLE budget_reservations (
    id                  TEXT PRIMARY KEY NOT NULL,
    company_id          TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id         TEXT REFERENCES employees(id) ON DELETE CASCADE,
    task_id             TEXT,
    origin              TEXT NOT NULL CHECK (origin IN ('owner', 'unattended')),
    est_cost_micros     INTEGER CHECK (est_cost_micros IS NULL OR est_cost_micros >= 0),
    est_tokens          INTEGER NOT NULL CHECK (est_tokens >= 0),
    created_at          TEXT NOT NULL,
    expires_at          TEXT NOT NULL,
    settled_at          TEXT,
    actual_cost_micros  INTEGER CHECK (actual_cost_micros IS NULL OR actual_cost_micros >= 0),
    actual_tokens       INTEGER CHECK (actual_tokens IS NULL OR actual_tokens >= 0)
);
CREATE INDEX idx_budget_reservations_open_company
    ON budget_reservations(company_id, expires_at) WHERE settled_at IS NULL;
CREATE INDEX idx_budget_reservations_open_employee
    ON budget_reservations(employee_id, expires_at) WHERE settled_at IS NULL;

-- A cap that warned (80%), stopped work (100%) or could not be checked because
-- usage was unpriced. One per cap, kind, period and cap amount, so raising a
-- cap mid-period can raise a fresh incident later.
CREATE TABLE budget_incidents (
    id              TEXT PRIMARY KEY NOT NULL,
    company_id      TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    employee_id     TEXT REFERENCES employees(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN ('warning', 'hard_stop', 'unpriced')),
    period          TEXT NOT NULL CHECK (period IN ('daily', 'monthly')),
    metric          TEXT NOT NULL CHECK (metric IN ('money', 'tokens')),
    period_start    TEXT NOT NULL,
    period_end      TEXT NOT NULL,
    cap_amount      INTEGER NOT NULL,
    currency        TEXT,
    used_amount     INTEGER NOT NULL,     -- micros (money) or tokens; known lower bound
    opened_at       TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('open', 'resolved')),
    resolution      TEXT CHECK (resolution IN ('raise_and_resume', 'keep_paused', 'dismissed')),
    resolved_by     TEXT,
    resolved_at     TEXT,
    new_cap_amount  INTEGER,
    note            TEXT,
    CHECK ((status = 'open') = (resolution IS NULL)),
    CHECK (status = 'open' OR (resolved_by IS NOT NULL AND resolved_at IS NOT NULL))
);
CREATE UNIQUE INDEX idx_budget_incidents_once
    ON budget_incidents(company_id, COALESCE(employee_id, ''), kind, period, metric, period_start, cap_amount);
CREATE INDEX idx_budget_incidents_company_status
    ON budget_incidents(company_id, status, opened_at DESC);
