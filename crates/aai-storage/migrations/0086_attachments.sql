-- Files the owner attaches to a message or a task (aai-app `attachments`).
--
-- The bytes are in `<data folder>/attachments/<id>`, never in a row and
-- never in an employee's workspace. A row is either staged (picked, not sent
-- yet: both target columns NULL) or belongs to exactly one target.
CREATE TABLE attachments (
    id           TEXT PRIMARY KEY NOT NULL,
    -- conversation_message | employee_message | task
    target_kind  TEXT,
    target_id    TEXT,
    name         TEXT NOT NULL,              -- as shown; never used as a path
    kind         TEXT NOT NULL,              -- recognised from the content
    media_type   TEXT NOT NULL,
    size_bytes   INTEGER NOT NULL,
    position     INTEGER NOT NULL DEFAULT 0, -- order within the target
    added_by     TEXT NOT NULL,              -- user id of the signed-in person
    created_at   TEXT NOT NULL,
    CHECK ((target_kind IS NULL) = (target_id IS NULL))
);
CREATE INDEX idx_attachments_target ON attachments(target_kind, target_id, position);

-- Which accounts a file was sent to. A conversation's files go again with
-- every message, so the owner is told when an account would get one for the
-- first time.
CREATE TABLE attachment_recipients (
    attachment_id TEXT NOT NULL REFERENCES attachments(id) ON DELETE CASCADE,
    account_id    TEXT NOT NULL,
    first_sent_at TEXT NOT NULL,
    PRIMARY KEY (attachment_id, account_id)
);

-- A row goes with what it belongs to, however that is removed (a cascade
-- fires these too). Files without a row are then removed by the app.
CREATE TRIGGER attachments_conversation_message_gone AFTER DELETE ON conversation_messages
BEGIN
    DELETE FROM attachments WHERE target_kind = 'conversation_message' AND target_id = OLD.id;
END;

CREATE TRIGGER attachments_employee_message_gone AFTER DELETE ON comms_messages
BEGIN
    DELETE FROM attachments WHERE target_kind = 'employee_message' AND target_id = OLD.id;
END;

-- Messages to employees are deleted by marking them; the text is kept for
-- audit, the files are not.
CREATE TRIGGER attachments_employee_message_deleted AFTER UPDATE OF deleted_at ON comms_messages
WHEN NEW.deleted_at IS NOT NULL
BEGIN
    DELETE FROM attachments WHERE target_kind = 'employee_message' AND target_id = OLD.id;
END;

CREATE TRIGGER attachments_task_gone AFTER DELETE ON tasks
BEGIN
    DELETE FROM attachments WHERE target_kind = 'task' AND target_id = OLD.id;
END;
