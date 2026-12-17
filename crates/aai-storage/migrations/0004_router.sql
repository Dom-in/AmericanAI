-- Intelligent Model Router: measured performance per (account, model, task kind).
--
-- One row accumulates what the router has observed when sending requests of a
-- given kind of work to a given model, plus later feedback from the task engine
-- about whether the produced work passed verification. Routing scores are
-- derived from these counters; nothing here is estimated or seeded.
CREATE TABLE router_model_stats (
    account_id         TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
    model_id           TEXT NOT NULL,
    task_kind          TEXT NOT NULL,                -- normalised label, e.g. "rust_development"
    requests           INTEGER NOT NULL DEFAULT 0,   -- attempts that reached the provider
    successes          INTEGER NOT NULL DEFAULT 0,
    total_latency_ms   INTEGER NOT NULL DEFAULT 0,   -- summed over successful requests only
    input_tokens       INTEGER NOT NULL DEFAULT 0,   -- provider-reported, successful requests
    output_tokens      INTEGER NOT NULL DEFAULT 0,
    known_cost_usd     REAL NOT NULL DEFAULT 0,      -- sum of costs that could be computed from known pricing
    verified_passes    INTEGER NOT NULL DEFAULT 0,   -- task engine: work passed verification
    verified_failures  INTEGER NOT NULL DEFAULT 0,   -- task engine: work failed verification
    updated_at         TEXT NOT NULL,
    PRIMARY KEY (account_id, model_id, task_kind)
);
CREATE INDEX idx_router_stats_kind ON router_model_stats(task_kind);
