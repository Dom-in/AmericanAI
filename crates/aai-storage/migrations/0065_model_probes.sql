-- Local-model capability probes (crate aai-models, `probe`; FG-08).
--
-- One row per probe run of one model on one local account, kept per exact
-- model id (the runtime's tag, e.g. "qwen3:8b-q4_K_M"), because results
-- depend on the quantisation. Probes only run against loopback endpoints;
-- cloud models are never probed.
--
-- tools / structured_output: 'passed', 'failed' (the model answered, wrongly)
-- or 'error' (no usable answer: server down, timeout, refused request).
-- context_bound is the owner's configured upper bound; context_passed is the
-- largest prompt size (tokens) at which the model still recalled a code given
-- at the start, context_failed_at the first size at which it did not.
-- tokens_per_sec is measured end to end over one generation request, NULL
-- when the server reported no token counts. `report` holds the full JSON.

CREATE TABLE model_probes (
    id                 INTEGER PRIMARY KEY,
    account_id         TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
    provider           TEXT NOT NULL,
    model_id           TEXT NOT NULL,
    started_at         TEXT NOT NULL,
    finished_at        TEXT NOT NULL,
    tools              TEXT NOT NULL CHECK (tools IN ('passed', 'failed', 'error')),
    structured_output  TEXT NOT NULL CHECK (structured_output IN ('passed', 'failed', 'error')),
    context_bound      INTEGER NOT NULL,
    context_passed     INTEGER,
    context_failed_at  INTEGER,
    tokens_per_sec     REAL,
    report             TEXT NOT NULL
);
CREATE INDEX idx_model_probes_model ON model_probes(account_id, model_id, id);
