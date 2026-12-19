-- Owner channel sessions (aai-security `SessionAuthority::owner_channel_actor`).
--
-- A verified button press from the owner's paired phone (aai-ownerlink) is
-- decided by a short-lived session of the owner with auth 'paired_channel'.
-- Such a session has no token (it can never be presented by a command), is
-- limited by the permission check to deciding held actions below Critical,
-- and is revoked as soon as the decision is applied.
--
-- SQLite cannot change a CHECK constraint in place, so the table is rebuilt.
-- No other table references security_sessions.

CREATE TABLE security_sessions_new (
    id            TEXT PRIMARY KEY NOT NULL,
    user_id       TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    token_hash    TEXT NOT NULL UNIQUE,
    auth          TEXT NOT NULL CHECK (auth IN ('unlocked', 'password', 'paired_channel')),
    created_at    TEXT NOT NULL,
    last_seen_at  TEXT NOT NULL,
    last_auth_at  TEXT NOT NULL,
    revoked_at    TEXT,
    revoke_reason TEXT
);

INSERT INTO security_sessions_new
    (id, user_id, token_hash, auth, created_at, last_seen_at, last_auth_at, revoked_at, revoke_reason)
SELECT id, user_id, token_hash, auth, created_at, last_seen_at, last_auth_at, revoked_at, revoke_reason
FROM security_sessions;

DROP TABLE security_sessions;
ALTER TABLE security_sessions_new RENAME TO security_sessions;
CREATE INDEX idx_security_sessions_user ON security_sessions(user_id, revoked_at);
