-- Universal model catalogue (crate aai-models).
--
-- * model_catalog: one row per (provider account, model id), or per
--   (provider kind, model id) for entries that apply to every account of a
--   provider (scope_key = '*'). Rows come only from discovery (a provider's
--   model listing) or from the owner's manual registration: nothing is seeded.
--   A model missing from the latest successful listing is kept with
--   available = 0 and unavailable_since set, so favourites and settings
--   survive; a failed listing changes nothing.
--   Prices are per million tokens, with currency, source and as_of. The
--   access tier defaults to 'unknown', never to a free tier.
--   Owner settings (enabled, favourite, per-request token cap, allowed
--   companies, priority) live here; the router enforces them.
-- * model_capabilities: one row per (catalogue row, capability) with
--   yes / no / unknown and where that value came from. Inferred values
--   (from the model name) are labelled 'inferred_from_name'.
-- * model_catalog_listings: the outcome of the last listing attempt per
--   scope, so a failed listing is visible and never mistaken for "no models".

CREATE TABLE model_catalog (
    id                     INTEGER PRIMARY KEY,
    provider               TEXT NOT NULL,
    account_id             TEXT REFERENCES provider_accounts(id) ON DELETE CASCADE,
    -- The account id, or '*' for a provider-wide entry.
    scope_key              TEXT NOT NULL,
    model_id               TEXT NOT NULL,
    family                 TEXT NOT NULL,
    display_name           TEXT NOT NULL,
    context_window         INTEGER,
    max_output_tokens      INTEGER,
    local                  INTEGER NOT NULL DEFAULT 0,
    origin                 TEXT NOT NULL CHECK (origin IN ('discovered', 'manual')),
    -- The owner edited name / context / max output: discovery keeps them.
    details_manual         INTEGER NOT NULL DEFAULT 0,
    price_input            REAL,
    price_output           REAL,
    price_cached_input     REAL,
    price_currency         TEXT,
    price_source           TEXT CHECK (price_source IN ('provider_api', 'manual', 'local')),
    price_source_url       TEXT,
    price_as_of            TEXT,
    access_tier            TEXT NOT NULL DEFAULT 'unknown' CHECK (access_tier IN (
                               'local', 'free_unlimited_claimed', 'free_daily_limit', 'free_monthly_limit',
                               'free_trial', 'promo_credits', 'paid', 'unknown')),
    tier_limit_text        TEXT,
    tier_source            TEXT CHECK (tier_source IN ('provider_api', 'manual', 'local')),
    tier_source_url        TEXT,
    tier_as_of             TEXT,
    enabled                INTEGER NOT NULL DEFAULT 1,
    favourite              INTEGER NOT NULL DEFAULT 0,
    max_tokens_per_request INTEGER,
    -- JSON array of company ids; NULL means every company may use the model.
    allowed_companies      TEXT,
    -- Lower is preferred, within the account.
    priority               INTEGER NOT NULL DEFAULT 100,
    available              INTEGER NOT NULL DEFAULT 1,
    unavailable_since      TEXT,
    first_seen_at          TEXT NOT NULL,
    last_seen_at           TEXT,
    updated_at             TEXT NOT NULL,
    CHECK ((account_id IS NULL AND scope_key = '*') OR (account_id IS NOT NULL AND scope_key = account_id)),
    CHECK ((price_input IS NULL) = (price_source IS NULL))
);
CREATE UNIQUE INDEX idx_model_catalog_key ON model_catalog(provider, scope_key, model_id);
CREATE INDEX idx_model_catalog_account ON model_catalog(account_id, model_id) WHERE account_id IS NOT NULL;
CREATE INDEX idx_model_catalog_name ON model_catalog(display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_family ON model_catalog(family, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_available ON model_catalog(available, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_enabled ON model_catalog(enabled, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_favourite ON model_catalog(favourite, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_local ON model_catalog(local, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_tier ON model_catalog(access_tier, display_name COLLATE NOCASE);
CREATE INDEX idx_model_catalog_first_seen ON model_catalog(first_seen_at);
CREATE INDEX idx_model_catalog_price ON model_catalog(price_input);
CREATE INDEX idx_model_catalog_context ON model_catalog(context_window);
CREATE INDEX idx_model_catalog_priority ON model_catalog(priority, display_name COLLATE NOCASE);

CREATE TABLE model_capabilities (
    catalog_id  INTEGER NOT NULL REFERENCES model_catalog(id) ON DELETE CASCADE,
    capability  TEXT NOT NULL CHECK (capability IN (
                    'streaming', 'tools', 'vision', 'structured_output', 'reasoning',
                    'embeddings', 'rerank', 'audio')),
    support     TEXT NOT NULL CHECK (support IN ('yes', 'no', 'unknown')),
    source      TEXT NOT NULL CHECK (source IN ('provider_api', 'manual', 'inferred_from_name', 'local')),
    PRIMARY KEY (catalog_id, capability)
) WITHOUT ROWID;
CREATE INDEX idx_model_capabilities_filter ON model_capabilities(capability, support, catalog_id);

CREATE TABLE model_catalog_listings (
    provider              TEXT NOT NULL,
    scope_key             TEXT NOT NULL,
    account_id            TEXT REFERENCES provider_accounts(id) ON DELETE CASCADE,
    last_attempt_at       TEXT NOT NULL,
    last_success_at       TEXT,
    last_failure_at       TEXT,
    last_error            TEXT,
    consecutive_failures  INTEGER NOT NULL DEFAULT 0,
    last_count            INTEGER,
    PRIMARY KEY (provider, scope_key)
);
CREATE INDEX idx_model_catalog_listings_account ON model_catalog_listings(account_id) WHERE account_id IS NOT NULL;
