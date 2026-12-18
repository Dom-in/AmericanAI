-- Human-side security (aai-security): local users, sessions, versioned
-- security policy and the tamper-evident audit trail.
-- Ids are UUIDv7 TEXT, timestamps RFC3339 TEXT (UTC, fixed micros format so
-- they compare lexicographically). Company / task / run ids are loose
-- references (no foreign keys): the audit trail outlives what it describes.
-- No password, PIN, recovery code or session token is stored here in a
-- reversible form: only Argon2id hashes and SHA-256 token digests.

-- Whether the app lock is on. Single row.
CREATE TABLE security_state (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    auth_mode  TEXT NOT NULL CHECK (auth_mode IN ('unlocked', 'locked')),
    updated_at TEXT NOT NULL
);

CREATE TABLE security_users (
    id                  TEXT PRIMARY KEY NOT NULL,
    display_name        TEXT NOT NULL,
    name_key            TEXT NOT NULL UNIQUE,      -- trimmed lower-case display name
    role                TEXT NOT NULL CHECK (role IN ('owner', 'admin', 'manager', 'member', 'viewer')),
    scope_all           INTEGER NOT NULL,          -- 1: every company; 0: only security_user_companies
    status              TEXT NOT NULL CHECK (status IN ('active', 'disabled')),
    password_hash       TEXT,                      -- Argon2id PHC string; NULL: no credential
    credential_kind     TEXT CHECK (credential_kind IN ('password', 'pin')),
    recovery_hash       TEXT,                      -- Argon2id PHC string of the one-time recovery code
    failed_attempts     INTEGER NOT NULL DEFAULT 0,
    locked_until        TEXT,
    last_failed_at      TEXT,
    password_changed_at TEXT,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

CREATE TABLE security_user_companies (
    user_id    TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    company_id TEXT NOT NULL,
    PRIMARY KEY (user_id, company_id)
);

-- token_hash is SHA-256 of a 256-bit random token; the token itself is never stored.
CREATE TABLE security_sessions (
    id            TEXT PRIMARY KEY NOT NULL,
    user_id       TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    token_hash    TEXT NOT NULL UNIQUE,
    auth          TEXT NOT NULL CHECK (auth IN ('unlocked', 'password')),
    created_at    TEXT NOT NULL,
    last_seen_at  TEXT NOT NULL,
    last_auth_at  TEXT NOT NULL,
    revoked_at    TEXT,
    revoke_reason TEXT
);
CREATE INDEX idx_security_sessions_user ON security_sessions(user_id, revoked_at);

-- Every version of the security policy. Append-only.
CREATE TABLE security_policy_versions (
    version         INTEGER PRIMARY KEY,
    policy          TEXT NOT NULL,                 -- SecurityPolicy JSON
    changed_by_kind TEXT NOT NULL,
    changed_by_id   TEXT,
    changed_at      TEXT NOT NULL,
    reason          TEXT NOT NULL
);
CREATE TRIGGER security_policy_versions_no_update BEFORE UPDATE ON security_policy_versions
BEGIN SELECT RAISE(ABORT, 'security_policy_versions is append-only'); END;
CREATE TRIGGER security_policy_versions_no_delete BEFORE DELETE ON security_policy_versions
BEGIN SELECT RAISE(ABORT, 'security_policy_versions is append-only'); END;

-- Checkpoints of audit rows that were exported as a sealed archive segment.
-- Append-only. Segments are contiguous: each starts where the previous ended.
CREATE TABLE security_audit_segments (
    id              TEXT PRIMARY KEY NOT NULL,
    first_seq       INTEGER NOT NULL UNIQUE,
    last_seq        INTEGER NOT NULL UNIQUE,
    entry_count     INTEGER NOT NULL,
    first_prev_hash TEXT NOT NULL,                 -- prev_hash of the first row in the segment
    last_hash       TEXT NOT NULL,                 -- hash of the last row: the chain continues from here
    export_sha256   TEXT NOT NULL,                 -- SHA-256 of the exported segment document
    sealed_at       TEXT NOT NULL,
    sealed_by_kind  TEXT NOT NULL,
    sealed_by_id    TEXT,
    key_id          TEXT NOT NULL,
    mac             TEXT NOT NULL,                 -- HMAC-SHA-256 over all columns above
    CHECK (first_seq >= 1 AND last_seq >= first_seq AND entry_count = last_seq - first_seq + 1)
);
CREATE TRIGGER security_audit_segments_no_update BEFORE UPDATE ON security_audit_segments
BEGIN SELECT RAISE(ABORT, 'security_audit_segments is append-only'); END;
CREATE TRIGGER security_audit_segments_no_delete BEFORE DELETE ON security_audit_segments
BEGIN SELECT RAISE(ABORT, 'security_audit_segments is append-only'); END;

-- The audit trail. seq is dense (1, 2, 3, ...). hash = SHA-256 over every
-- other column of the row including prev_hash, so rows form a chain; mac is
-- HMAC-SHA-256 of the hash under a key that is NOT in this database.
CREATE TABLE security_audit (
    seq           INTEGER PRIMARY KEY,
    id            TEXT NOT NULL UNIQUE,
    at            TEXT NOT NULL,
    actor_kind    TEXT NOT NULL CHECK (actor_kind IN ('human', 'employee', 'system', 'device')),
    actor_id      TEXT,
    session_id    TEXT,
    action        TEXT NOT NULL,
    resource_kind TEXT NOT NULL,
    resource_id   TEXT,
    outcome       TEXT NOT NULL CHECK (outcome IN ('allowed', 'denied', 'failed')),
    risk          TEXT CHECK (risk IN ('low', 'medium', 'high', 'critical')),
    reason        TEXT,
    company_id    TEXT,
    task_id       TEXT,
    run_id        TEXT,
    details       TEXT NOT NULL,                   -- JSON, redacted before it is written
    prev_hash     TEXT NOT NULL UNIQUE,            -- UNIQUE: the chain cannot fork
    hash          TEXT NOT NULL UNIQUE,
    key_id        TEXT NOT NULL,
    mac           TEXT NOT NULL
);
CREATE INDEX idx_security_audit_at ON security_audit(at);
CREATE INDEX idx_security_audit_actor ON security_audit(actor_kind, actor_id, seq);
CREATE INDEX idx_security_audit_action ON security_audit(action, seq);
CREATE INDEX idx_security_audit_company ON security_audit(company_id, seq);
CREATE INDEX idx_security_audit_task ON security_audit(task_id);
CREATE INDEX idx_security_audit_run ON security_audit(run_id);

CREATE TRIGGER security_audit_no_update BEFORE UPDATE ON security_audit
BEGIN SELECT RAISE(ABORT, 'security_audit is append-only'); END;

-- A row may only be removed after it was exported into a sealed segment whose
-- checkpoint is kept above. There is no other way to delete audit rows.
CREATE TRIGGER security_audit_no_delete BEFORE DELETE ON security_audit
WHEN NOT EXISTS (
    SELECT 1 FROM security_audit_segments s WHERE OLD.seq BETWEEN s.first_seq AND s.last_seq
)
BEGIN SELECT RAISE(ABORT, 'security_audit is append-only: rows leave only through a sealed archive segment'); END;
