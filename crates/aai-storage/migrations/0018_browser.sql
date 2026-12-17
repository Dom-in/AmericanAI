-- Web research (aai-browser).
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC), JSON columns are owned by
-- Rust types. company_id / employee_id are opaque ids owned by other subsystems
-- and deliberately not foreign keys, so the audit trail outlives the entity.
--
-- Nothing here is a secret. Search API keys are resolved through a SecretLookup
-- at request time and never written to these tables. No cookies, credentials or
-- browser-profile data are stored: authenticated browsing is out of scope.
--
-- Every body, title, excerpt and URL in these tables is untrusted web content.

-- Domain allow/deny rules per scope.
CREATE TABLE browser_domain_rules (
    id          TEXT PRIMARY KEY NOT NULL,
    scope_kind  TEXT NOT NULL CHECK (scope_kind IN ('global', 'company', 'employee')),
    scope_id    TEXT NOT NULL DEFAULT '',        -- '' for global
    pattern     TEXT NOT NULL,                   -- 'example.com' or '*.example.com'
    action      TEXT NOT NULL CHECK (action IN ('allow', 'deny')),
    created_by  TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    UNIQUE (scope_kind, scope_id, pattern, action)
);

-- Response cache, keyed by canonical request URL.
CREATE TABLE browser_cache (
    cache_key        TEXT PRIMARY KEY NOT NULL,
    final_url        TEXT NOT NULL,
    redirect_chain   TEXT NOT NULL,              -- JSON [RedirectHop]
    status           INTEGER NOT NULL,
    content_type     TEXT NOT NULL,
    content_language TEXT,
    etag             TEXT,
    last_modified    TEXT,
    body             BLOB NOT NULL,
    content_hash     TEXT NOT NULL,              -- SHA-256 hex of body
    truncated        INTEGER NOT NULL DEFAULT 0,
    fetched_at       TEXT NOT NULL,
    expires_at       TEXT NOT NULL
);
CREATE INDEX idx_browser_cache_expires ON browser_cache(expires_at);

-- One row per fetch or search attempt, successful or not.
CREATE TABLE browser_audit (
    id           TEXT PRIMARY KEY NOT NULL,
    at           TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('fetch', 'search')),
    actor        TEXT NOT NULL,
    company_id   TEXT,
    employee_id  TEXT,
    session_id   TEXT,
    target       TEXT NOT NULL,                  -- requested URL, or the search query
    final_url    TEXT,
    outcome      TEXT NOT NULL,                  -- ok | cache_hit | blocked | error
    status       INTEGER,
    bytes        INTEGER NOT NULL DEFAULT 0,
    duration_ms  INTEGER NOT NULL DEFAULT 0,
    decisions    TEXT NOT NULL,                  -- JSON [PolicyDecision]
    error        TEXT
);
CREATE INDEX idx_browser_audit_at ON browser_audit(at);
CREATE INDEX idx_browser_audit_session ON browser_audit(session_id);

-- Research sessions.
CREATE TABLE browser_sessions (
    id           TEXT PRIMARY KEY NOT NULL,
    company_id   TEXT,
    employee_id  TEXT,
    created_by   TEXT NOT NULL,
    question     TEXT NOT NULL,
    budget       TEXT NOT NULL,                  -- SessionBudget JSON
    max_pages    INTEGER NOT NULL,               -- copy of budget.max_pages for the atomic reservation
    pages_used   INTEGER NOT NULL DEFAULT 0,
    bytes_used   INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    closed_at    TEXT
);
CREATE INDEX idx_browser_sessions_company ON browser_sessions(company_id);

CREATE TABLE browser_session_queries (
    id           TEXT PRIMARY KEY NOT NULL,
    session_id   TEXT NOT NULL REFERENCES browser_sessions(id) ON DELETE CASCADE,
    query        TEXT NOT NULL,
    provider     TEXT NOT NULL,
    result_count INTEGER NOT NULL,
    at           TEXT NOT NULL
);
CREATE INDEX idx_browser_session_queries ON browser_session_queries(session_id);

CREATE TABLE browser_session_pages (
    id            TEXT PRIMARY KEY NOT NULL,
    session_id    TEXT NOT NULL REFERENCES browser_sessions(id) ON DELETE CASCADE,
    url           TEXT NOT NULL,
    canonical_url TEXT NOT NULL,
    outcome       TEXT NOT NULL,                 -- ok | cache_hit | blocked | error
    status        INTEGER,
    bytes         INTEGER NOT NULL DEFAULT 0,
    at            TEXT NOT NULL
);
CREATE INDEX idx_browser_session_pages ON browser_session_pages(session_id);

-- A citable source: one per canonical URL per session.
CREATE TABLE browser_sources (
    id            TEXT PRIMARY KEY NOT NULL,
    session_id    TEXT NOT NULL REFERENCES browser_sessions(id) ON DELETE CASCADE,
    canonical_url TEXT NOT NULL,
    url           TEXT NOT NULL,                 -- final URL after redirects
    title         TEXT,
    accessed_at   TEXT NOT NULL,
    content_hash  TEXT NOT NULL,                 -- SHA-256 hex of the fetched body
    UNIQUE (session_id, canonical_url)
);

-- Quoted excerpts. Offsets are character (Unicode scalar) offsets into the
-- extracted text of the document version identified by content_hash.
CREATE TABLE browser_excerpts (
    id          TEXT PRIMARY KEY NOT NULL,
    source_id   TEXT NOT NULL REFERENCES browser_sources(id) ON DELETE CASCADE,
    text        TEXT NOT NULL,
    content_hash TEXT NOT NULL,                  -- body hash of the document version the offsets index
    start_char  INTEGER NOT NULL,
    end_char    INTEGER NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX idx_browser_excerpts_source ON browser_excerpts(source_id);
