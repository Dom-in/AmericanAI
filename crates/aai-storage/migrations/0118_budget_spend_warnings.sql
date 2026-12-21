-- Spend warnings (crate aai-budget, spend_warning.rs): a money cap's known
-- spend in its current period reached 70% or 85% of the cap. The warning is
-- worked out from `model_usage` each time it is read; this table only keeps
-- what was already done with it, so each threshold is told once per period.
--
-- notified_at: the desktop notification went out.
-- dismissed_at / dismissed_by: a person closed the notice in the app.
CREATE TABLE budget_spend_warnings (
    cap_id        TEXT NOT NULL REFERENCES budget_caps(id) ON DELETE CASCADE,
    period_start  TEXT NOT NULL,
    threshold     INTEGER NOT NULL CHECK (threshold IN (70, 85)),
    notified_at   TEXT,
    dismissed_at  TEXT,
    dismissed_by  TEXT,
    PRIMARY KEY (cap_id, period_start, threshold),
    CHECK ((dismissed_at IS NULL) = (dismissed_by IS NULL))
);
