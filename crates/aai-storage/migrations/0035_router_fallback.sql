-- Router failover state that must survive a restart.
--
-- router_breakers: one circuit breaker per model on an account, per account,
-- and per provider. `state` is 'closed' (counting failures) or 'open' (not
-- used before `until`); an open breaker whose `until` has passed is
-- half-open: up to a bounded number of trial requests (`trials`) may go
-- through, and the first success closes it (the row is deleted), the first
-- failure re-opens it with a longer back-off. `needs_owner` marks a breaker
-- that never re-opens by itself (rejected credentials): `until` is NULL and
-- only the owner clears it. These complement, and never replace, the
-- gateway's account health: a candidate is skipped while either says so.
CREATE TABLE router_breakers (
    scope           TEXT NOT NULL,              -- 'model' | 'account' | 'provider'
    scope_key       TEXT NOT NULL,              -- "<account>/<model>", "<account>" or "<provider>"
    account_id      TEXT REFERENCES provider_accounts(id) ON DELETE CASCADE,  -- NULL for provider scope
    model_id        TEXT,                       -- model scope only
    provider        TEXT NOT NULL,              -- snake_case provider kind
    state           TEXT NOT NULL,              -- 'closed' | 'open'
    failures        INTEGER NOT NULL,           -- consecutive failures since the last success
    until           TEXT,                       -- RFC3339; NULL while closed or when the owner must act
    trials          INTEGER NOT NULL DEFAULT 0, -- half-open trial requests let through
    needs_owner     INTEGER NOT NULL DEFAULT 0, -- 1 = stays open until the owner acts
    reason          TEXT NOT NULL,              -- router failure kind, e.g. "rate_limited"
    message         TEXT NOT NULL,              -- the provider's error, for the UI
    retry_after_ms  INTEGER,                    -- provider-requested wait, when it gave one
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (scope, scope_key)
);
CREATE INDEX idx_router_breakers_account ON router_breakers(account_id);

-- router_fallback_state: an employee whose preferred option (first entry of
-- the owner's fallback chain) could not be used and who is working on a
-- backup. The row is removed when a real request to the preferred option
-- succeeds again. The current account is informational and deliberately has
-- no foreign key: removing that account must not erase when and why the
-- fallback began.
CREATE TABLE router_fallback_state (
    employee_id           TEXT PRIMARY KEY NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    preferred_model       TEXT,                 -- NULL = any model of the provider
    preferred_provider    TEXT,                 -- snake_case provider kind; NULL = any provider
    preferred_account_id  TEXT,                 -- the owner's preferred account, if named
    current_account_id    TEXT NOT NULL,
    current_model         TEXT NOT NULL,
    since                 TEXT NOT NULL,        -- RFC3339; when the employee left the preferred option
    reason                TEXT NOT NULL,        -- why the preferred option could not be used then
    updated_at            TEXT NOT NULL
);
