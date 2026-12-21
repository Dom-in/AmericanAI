-- "Check it now" in the hire step (crate aai-models, store `tool_checks`).
--
-- One row per model on one account: the latest answer to one real request
-- that asked the model to call a harmless made-up tool. Sent only when a
-- person clicks, for a model whose provider does not say whether it can use
-- tools. Kept apart from what the provider reports (models.info) and from the
-- local lab's probes (model_probes).
--
-- passed: 1 the model called the tool correctly, 0 it answered without doing
-- so. A request that failed or was cut short says nothing and is not stored.

CREATE TABLE model_tool_checks (
    account_id  TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
    model_id    TEXT NOT NULL,
    checked_at  TEXT NOT NULL,
    passed      INTEGER NOT NULL CHECK (passed IN (0, 1)),
    detail      TEXT NOT NULL,
    PRIMARY KEY (account_id, model_id)
);
