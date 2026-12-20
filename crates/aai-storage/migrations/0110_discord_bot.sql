-- The owner's Discord bot (crates/aai-ownerlink `discord`): talk to the
-- employees from a direct message with the bot, or from chosen channels by
-- mentioning it. Off by default: no row exists until the owner sets it up.
--
-- The bot token is NEVER stored here, only the name of its entry in the OS
-- credential store. Pairing codes are stored as digests only.

-- 1. A session of the owner for one command from a chat service: auth
--    'paired_chat'. It has no token, may read tasks, write to employees,
--    create tasks and pause work, and decides no approval. SQLite cannot
--    change a CHECK in place, so the table is rebuilt (as in 0055). No other
--    table references it.
CREATE TABLE security_sessions_new (
    id            TEXT PRIMARY KEY NOT NULL,
    user_id       TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    token_hash    TEXT NOT NULL UNIQUE,
    auth          TEXT NOT NULL CHECK (auth IN ('unlocked', 'password', 'paired_channel', 'paired_chat')),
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

-- 2. 'discord' joins the owner link's channels. Its row keeps the same
--    things as Telegram's (on, paused, error, salt, credential name); the
--    paired people are in discord_people.
CREATE TABLE owner_link_channels_new (
    channel        TEXT PRIMARY KEY CHECK (channel IN ('telegram', 'phone_app', 'discord')),
    enabled        INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    paused         INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1)),
    secret_ref     TEXT,
    hash_salt      TEXT NOT NULL,
    sender_chat_id TEXT,
    sender_user_id TEXT,
    sender_hash    TEXT,
    paired_at      TEXT,
    poll_offset    INTEGER,
    last_error     TEXT,
    updated_at     TEXT NOT NULL
);
INSERT INTO owner_link_channels_new
    (channel, enabled, paused, secret_ref, hash_salt, sender_chat_id, sender_user_id, sender_hash, paired_at, poll_offset, last_error, updated_at)
SELECT channel, enabled, paused, secret_ref, hash_salt, sender_chat_id, sender_user_id, sender_hash, paired_at, poll_offset, last_error, updated_at
FROM owner_link_channels;
DROP TABLE owner_link_channels;
ALTER TABLE owner_link_channels_new RENAME TO owner_link_channels;

-- 3. What Discord said about the bot when it was set up.
CREATE TABLE discord_bot (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    application_id TEXT NOT NULL,
    bot_user_id    TEXT NOT NULL,
    name           TEXT NOT NULL,
    -- Anyone may add the bot to their server (the portal's "Public Bot").
    is_public      INTEGER NOT NULL CHECK (is_public IN (0, 1))
);

-- 4. The only accounts the bot listens to, by numeric id. One counts only
--    after it has sent the pairing code in a direct message.
CREATE TABLE discord_people (
    user_id         TEXT PRIMARY KEY,
    label           TEXT NOT NULL,
    added_at        TEXT NOT NULL,
    paired_at       TEXT,
    -- Salted digest, for the events and the audit trail.
    sender_hash     TEXT NOT NULL,
    dm_channel_id   TEXT,
    -- The newest direct message acted on. Anything at or below it is a repeat.
    last_message_id INTEGER NOT NULL DEFAULT 0,
    -- Who plain text goes to: the employee asked last.
    talking_to      TEXT
);

-- 5. Server channels where a paired person may mention the bot.
CREATE TABLE discord_channels (
    channel_id      TEXT PRIMARY KEY,
    guild_id        TEXT NOT NULL,
    name            TEXT NOT NULL,
    -- 0: answers go to the person's direct messages. 1: into the channel.
    details         INTEGER NOT NULL DEFAULT 0 CHECK (details IN (0, 1)),
    added_at        TEXT NOT NULL,
    last_message_id INTEGER NOT NULL DEFAULT 0
);

-- 6. Messages to send.
CREATE TABLE discord_outbox (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Discord's `nonce`: a message sent twice by a retry appears once.
    nonce      TEXT NOT NULL UNIQUE,
    channel_id TEXT NOT NULL,
    body       TEXT NOT NULL,
    silent     INTEGER NOT NULL DEFAULT 0 CHECK (silent IN (0, 1)),
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

-- 7. Messages to employees that came from Discord and wait for an answer.
CREATE TABLE discord_asks (
    message_id  TEXT PRIMARY KEY,
    employee_id TEXT NOT NULL,
    user_id     TEXT NOT NULL REFERENCES discord_people(user_id) ON DELETE CASCADE,
    -- Where it was asked; NULL for a direct message.
    channel_id  TEXT REFERENCES discord_channels(channel_id) ON DELETE CASCADE,
    -- The last thing said about waiting, so it is said once.
    told        TEXT,
    created_at  TEXT NOT NULL
);
