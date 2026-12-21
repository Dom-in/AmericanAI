-- Per-step trace for runs.
--
-- Model requests already land in `model_usage` with tokens, cache tokens,
-- latency and cost as the provider reported them. These two columns tie a
-- request to the run and step that made it, so the trace is read from the
-- same rows budgets and analytics use (nothing is copied). NULL for every
-- request that was not made by a run step (chat, planning, older rows).
ALTER TABLE model_usage ADD COLUMN run_id TEXT;
ALTER TABLE model_usage ADD COLUMN run_step INTEGER;
CREATE INDEX idx_usage_run ON model_usage(run_id, run_step);

-- What an external CLI agent reported about one launch for a run. These are
-- not gateway requests and are not billed through an AmericanAI account, so
-- they are kept apart from `model_usage` and never count against a budget.
-- Every token column is NULL when the CLI did not report it; the cache
-- columns are as the CLI reported them (Claude Code counts them apart from
-- input_tokens). `price_provider` is the vendor whose API list price applies
-- to `model_id`, when the CLI's output format names one.
CREATE TABLE ext_run_usage (
    id                 TEXT PRIMARY KEY NOT NULL,
    run_id             TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    agent_id           TEXT NOT NULL,
    model_id           TEXT,
    price_provider     TEXT,
    input_tokens       INTEGER,
    output_tokens      INTEGER,
    cache_read_tokens  INTEGER,
    cache_write_tokens INTEGER,
    duration_ms        INTEGER NOT NULL,
    at                 TEXT NOT NULL
);
CREATE INDEX idx_ext_run_usage_run ON ext_run_usage(run_id, at);
