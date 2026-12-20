-- Spend check-ins (crate aai-budget, src/check_in.rs): a task stops and asks
-- the owner once when its own model spend passes an amount the owner set.
-- This is on top of the caps in 0033, which cover a whole company or employee
-- for a period. Spend itself is read from `model_usage`, never stored here
-- except as the figure the question was asked with.

-- The amount for one company, in micros (millionths) of a US dollar, the
-- currency costs are recorded in. No row: check-ins are off (the default).
CREATE TABLE spend_check_in_settings (
    company_id     TEXT PRIMARY KEY NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    amount_micros  INTEGER NOT NULL CHECK (amount_micros > 0),
    updated_at     TEXT NOT NULL,
    updated_by     TEXT NOT NULL
);

-- One row per task that asked, so a task asks once.
-- answer NULL: waiting for the owner, the task makes no model call.
-- 'keep_paused': the owner said no for now, still no model call.
-- 'keep_going': the task goes on and is not asked again.
CREATE TABLE spend_check_ins (
    task_id            TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    company_id         TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    amount_micros      INTEGER NOT NULL,
    spent_micros       INTEGER NOT NULL,
    -- Successful requests with no recorded cost: spent_micros is then a lower bound.
    unpriced_requests  INTEGER NOT NULL,
    asked_at           TEXT NOT NULL,
    answer             TEXT CHECK (answer IN ('keep_going', 'keep_paused')),
    answered_by        TEXT,
    answered_at        TEXT,
    CHECK ((answer IS NULL) = (answered_by IS NULL)),
    CHECK ((answer IS NULL) = (answered_at IS NULL))
);
CREATE INDEX idx_spend_check_ins_company ON spend_check_ins(company_id, answer);
