-- Answers in the chat with employees (aai-app team_chat). No message
-- is copied: both tables point at comms_messages and at tasks. Nothing here
-- approves an action or grants anything.

-- How the employee is told who wrote a note, when it is not the owner.
ALTER TABLE owner_notes ADD COLUMN sender TEXT;

-- One attempt to answer a person.
CREATE TABLE chat_replies (
    id          TEXT PRIMARY KEY NOT NULL,
    employee_id TEXT NOT NULL,
    company_id  TEXT NOT NULL,
    -- engine: a task run; how it stands is read from that run.
    -- cli: the employee's external agent program; how it stands is kept here.
    path        TEXT NOT NULL CHECK (path IN ('engine', 'cli')),
    -- Whose conversation it answers (aai-comms participant key).
    with_person TEXT NOT NULL,
    task_id     TEXT UNIQUE,
    state       TEXT NOT NULL CHECK (state IN ('working', 'waiting', 'done', 'stopped')),
    -- What it waits for, or why it stopped.
    reason      TEXT,
    -- The posted answer.
    message_id  TEXT,
    started_at  TEXT NOT NULL,
    ended_at    TEXT,
    -- What an agent program reported for its answer, as ext_run_usage keeps
    -- it for runs: not billed through an AmericanAI account, never counted
    -- against a budget, NULL where nothing was reported. The cost is the
    -- program's own estimate at API list prices, not a bill.
    agent_id           TEXT,
    input_tokens       INTEGER,
    output_tokens      INTEGER,
    cache_read_tokens  INTEGER,
    cache_write_tokens INTEGER,
    reported_cost_usd  REAL,
    duration_ms        INTEGER,
    CHECK ((path = 'engine') = (task_id IS NOT NULL))
);
CREATE INDEX idx_chat_replies_employee ON chat_replies(employee_id, started_at);

-- What became of each message a person sent from the chat.
CREATE TABLE chat_deliveries (
    message_id  TEXT PRIMARY KEY NOT NULL REFERENCES comms_messages(id) ON DELETE CASCADE,
    employee_id TEXT NOT NULL,
    company_id  TEXT NOT NULL,
    author      TEXT NOT NULL,        -- aai-comms participant key
    sent_by     TEXT NOT NULL,
    sender      TEXT,                 -- as owner_notes.sender
    -- waiting:   goes out by itself
    -- held:      goes out only when a person presses Send
    -- in_run:    an owner note of task_id (read once the note is delivered)
    -- answering: given to the employee's agent program (reply_id)
    -- delivered: that program answered it
    state       TEXT NOT NULL CHECK (state IN ('waiting', 'held', 'in_run', 'answering', 'delivered')),
    reason      TEXT,
    -- What the owner has to do first: allow | sign_in | install.
    needs       TEXT,
    note_id     TEXT,
    task_id     TEXT,
    reply_id    TEXT REFERENCES chat_replies(id) ON DELETE SET NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX idx_chat_deliveries_state ON chat_deliveries(state, employee_id);
CREATE INDEX idx_chat_deliveries_reply ON chat_deliveries(reply_id);
