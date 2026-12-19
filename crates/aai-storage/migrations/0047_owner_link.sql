-- Owner link (crates/aai-ownerlink): an optional owner channel (Telegram
-- first, the AmericanAI phone app later) for approvals, notices and the
-- emergency stop. Off by default: no row exists until the owner enables a
-- channel at the desk.
--
-- Secrets are NEVER stored here. `secret_ref` is only the name of the entry
-- in the OS credential store. Raw approval tokens and pairing codes are never
-- stored either: only their SHA-256 digests.

CREATE TABLE owner_link_channels (
    channel        TEXT PRIMARY KEY CHECK (channel IN ('telegram', 'phone_app')),
    enabled        INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    paused         INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1)),
    secret_ref     TEXT,
    -- Per-install salt for sender digests written to the audit trail.
    hash_salt      TEXT NOT NULL,
    -- The ONE allowed sender. chat id is needed to send; not a secret.
    sender_chat_id TEXT,
    sender_user_id TEXT,
    sender_hash    TEXT,
    paired_at      TEXT,
    -- Next getUpdates offset (last confirmed update_id + 1).
    poll_offset    INTEGER,
    last_error     TEXT,
    updated_at     TEXT NOT NULL
);

-- At most one live pairing code per channel.
CREATE TABLE owner_link_pairing (
    channel         TEXT PRIMARY KEY,
    code_hash       TEXT NOT NULL,
    expires_at      TEXT NOT NULL,
    failed_attempts INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL
);

-- One opaque token per button on a message we sent. Single use; using any
-- token of an approval voids its siblings.
CREATE TABLE owner_link_tokens (
    token_hash    TEXT PRIMARY KEY,
    channel       TEXT NOT NULL,
    approval_id   TEXT NOT NULL,
    approval_kind TEXT NOT NULL,
    verdict       TEXT NOT NULL CHECK (verdict IN ('approve', 'deny')),
    message_ref   TEXT,
    expires_at    TEXT NOT NULL,
    used_at       TEXT,
    created_at    TEXT NOT NULL
);

CREATE INDEX owner_link_tokens_by_approval ON owner_link_tokens (approval_id);

-- Outbound queue: notices are queued without any network call and sent by
-- the runner under the rate limit.
CREATE TABLE owner_link_outbox (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    channel          TEXT NOT NULL,
    kind             TEXT NOT NULL,
    body             TEXT NOT NULL,
    approval_id      TEXT,
    approval_kind    TEXT,
    phone_approvable INTEGER NOT NULL DEFAULT 0 CHECK (phone_approvable IN (0, 1)),
    attempts         INTEGER NOT NULL DEFAULT 0,
    created_at       TEXT NOT NULL,
    sent_at          TEXT
);

CREATE INDEX owner_link_outbox_pending ON owner_link_outbox (channel, id) WHERE sent_at IS NULL;

-- Local log of what happened on the link (pairing, rejected senders,
-- decisions, stops). Mirrored into the audit trail by the app.
CREATE TABLE owner_link_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    channel     TEXT NOT NULL,
    kind        TEXT NOT NULL,
    sender_hash TEXT,
    approval_id TEXT,
    detail      TEXT NOT NULL,
    at          TEXT NOT NULL
);

CREATE INDEX owner_link_events_by_channel ON owner_link_events (channel, id);
