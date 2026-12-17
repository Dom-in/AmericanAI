-- Internal communication platform and owner notifications (crate: aai-comms).
--
-- Organisational entities (companies, departments, employees, projects, tasks)
-- are referenced by id only and deliberately carry no foreign keys: the comms
-- crate does not depend on the org/task schemas. Participants are stored as
-- 'owner' | 'system' | 'employee:<uuid>'.

CREATE TABLE comms_channels (
    id           TEXT PRIMARY KEY NOT NULL,
    company_id   TEXT,
    kind         TEXT NOT NULL,     -- direct | team | department | project | announcements | task
    scope_id     TEXT,              -- department / project / task id for scoped kinds
    direct_key   TEXT UNIQUE,       -- canonical 'a|b' participant pair, direct channels only
    name         TEXT NOT NULL,
    topic        TEXT NOT NULL DEFAULT '',
    guard        TEXT,              -- per-channel chatter guard override (JSON), NULL = service default
    created_by   TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    archived_at  TEXT
);
-- One discussion per task, one announcements channel per company.
CREATE UNIQUE INDEX idx_comms_channels_task ON comms_channels(scope_id) WHERE kind = 'task';
CREATE UNIQUE INDEX idx_comms_channels_announce ON comms_channels(company_id) WHERE kind = 'announcements';
CREATE INDEX idx_comms_channels_company ON comms_channels(company_id, kind);
CREATE INDEX idx_comms_channels_scope ON comms_channels(kind, scope_id);

CREATE TABLE comms_members (
    channel_id   TEXT NOT NULL REFERENCES comms_channels(id) ON DELETE CASCADE,
    participant  TEXT NOT NULL,
    joined_at    TEXT NOT NULL,
    PRIMARY KEY (channel_id, participant)
);
CREATE INDEX idx_comms_members_participant ON comms_members(participant);

-- `seq` is the single ordering key for messages: monotonic, never reused, and
-- the rowid the full-text index is keyed on.
CREATE TABLE comms_messages (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    id           TEXT NOT NULL UNIQUE,
    channel_id   TEXT NOT NULL REFERENCES comms_channels(id) ON DELETE CASCADE,
    author       TEXT NOT NULL,
    kind         TEXT NOT NULL,
    body         TEXT NOT NULL,
    payload      TEXT NOT NULL DEFAULT 'null',   -- typed payload for structured kinds
    thread_root  TEXT,                           -- id of the top-level message this replies to
    refs         TEXT NOT NULL DEFAULT '{}',     -- {tasks, mentions, messages}
    attachments  TEXT NOT NULL DEFAULT '[]',
    created_at   TEXT NOT NULL,
    edited_at    TEXT,
    deleted_at   TEXT
);
CREATE INDEX idx_comms_messages_channel ON comms_messages(channel_id, seq);
CREATE INDEX idx_comms_messages_thread ON comms_messages(thread_root, seq) WHERE thread_root IS NOT NULL;
CREATE INDEX idx_comms_messages_author ON comms_messages(channel_id, author, created_at);

-- Full-text index over live message bodies. Soft-deleted messages are removed
-- from the index by the update trigger.
CREATE VIRTUAL TABLE comms_messages_fts USING fts5(body, tokenize = 'unicode61 remove_diacritics 2');

CREATE TRIGGER comms_messages_fts_ai AFTER INSERT ON comms_messages
WHEN NEW.deleted_at IS NULL
BEGIN
    INSERT INTO comms_messages_fts (rowid, body) VALUES (NEW.seq, NEW.body);
END;

CREATE TRIGGER comms_messages_fts_ad AFTER DELETE ON comms_messages
BEGIN
    DELETE FROM comms_messages_fts WHERE rowid = OLD.seq;
END;

CREATE TRIGGER comms_messages_fts_au AFTER UPDATE OF body, deleted_at ON comms_messages
BEGIN
    DELETE FROM comms_messages_fts WHERE rowid = OLD.seq;
    INSERT INTO comms_messages_fts (rowid, body)
        SELECT NEW.seq, NEW.body WHERE NEW.deleted_at IS NULL;
END;

CREATE TABLE comms_read_state (
    channel_id            TEXT NOT NULL REFERENCES comms_channels(id) ON DELETE CASCADE,
    participant           TEXT NOT NULL,
    last_read_seq         INTEGER NOT NULL,
    last_read_message_id  TEXT NOT NULL,
    updated_at            TEXT NOT NULL,
    PRIMARY KEY (channel_id, participant)
);

CREATE TABLE comms_presence (
    employee_id   TEXT PRIMARY KEY NOT NULL,
    status        TEXT NOT NULL,     -- online | working | away | offline
    status_text   TEXT NOT NULL DEFAULT '',
    last_seen_at  TEXT,
    updated_at    TEXT NOT NULL
);

-- Things a participant must look at: one entry per (recipient, message).
CREATE TABLE comms_inbox (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    recipient   TEXT NOT NULL,
    reason      TEXT NOT NULL,       -- mention | direct_message | task_assignment | review_request | approval_request | escalation
    message_id  TEXT NOT NULL REFERENCES comms_messages(id) ON DELETE CASCADE,
    channel_id  TEXT NOT NULL REFERENCES comms_channels(id) ON DELETE CASCADE,
    created_at  TEXT NOT NULL,
    handled_at  TEXT,
    UNIQUE (recipient, message_id)
);
CREATE INDEX idx_comms_inbox_recipient ON comms_inbox(recipient, handled_at, id);

CREATE TABLE comms_summaries (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    channel_id       TEXT NOT NULL REFERENCES comms_channels(id) ON DELETE CASCADE,
    from_seq         INTEGER NOT NULL,
    to_seq           INTEGER NOT NULL,
    from_message_id  TEXT NOT NULL,
    to_message_id    TEXT NOT NULL,
    message_count    INTEGER NOT NULL,
    generator        TEXT NOT NULL,   -- name of the summariser that produced it
    summary          TEXT NOT NULL,
    created_at       TEXT NOT NULL
);
CREATE INDEX idx_comms_summaries_channel ON comms_summaries(channel_id, to_seq);

-- Notifications for the human owner. Separate from agent-to-agent messages.
CREATE TABLE notifications (
    id            TEXT PRIMARY KEY NOT NULL,
    kind          TEXT NOT NULL,
    severity      INTEGER NOT NULL,   -- 0 info | 1 success | 2 warning | 3 critical
    title         TEXT NOT NULL,
    body          TEXT NOT NULL DEFAULT '',
    task_id       TEXT,
    project_id    TEXT,
    employee_id   TEXT,
    company_id    TEXT,
    account_id    TEXT,
    dedupe_key    TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    read_at       TEXT,
    dismissed_at  TEXT
);
CREATE INDEX idx_notifications_created ON notifications(created_at DESC);
CREATE INDEX idx_notifications_unread ON notifications(read_at, dismissed_at);
CREATE INDEX idx_notifications_dedupe ON notifications(dedupe_key, created_at);
