-- What Claude Code says a launch would cost, and the tokens per model.
--
-- `cli_estimate_usd` is the CLI's own `total_cost_usd`. Its vendor documents
-- it as a client-side estimate, not billing data. Like the rest of
-- `ext_run_usage` it is apart from `model_usage`: it is no spending and
-- never counts against a budget. NULL when the CLI gave none, and for every
-- launch before this migration.
ALTER TABLE ext_run_usage ADD COLUMN cli_estimate_usd REAL;

-- One row per model of a launch, when the CLI reported its tokens that way.
-- Counts are NULL when not reported; cache counts are not part of
-- `input_tokens`, as in `ext_run_usage`.
CREATE TABLE ext_run_model_usage (
    usage_id           TEXT NOT NULL REFERENCES ext_run_usage(id) ON DELETE CASCADE,
    model_id           TEXT NOT NULL,
    input_tokens       INTEGER,
    output_tokens      INTEGER,
    cache_read_tokens  INTEGER,
    cache_write_tokens INTEGER,
    PRIMARY KEY (usage_id, model_id)
);
