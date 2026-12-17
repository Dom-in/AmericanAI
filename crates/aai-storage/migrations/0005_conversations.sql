-- Chat conversations (AI Workspace).
--
-- Messages are stored in the provider-NEUTRAL format (`aai_gateway::Message`
-- content parts as JSON), never in a vendor wire format. That is what lets a
-- conversation continue on a different account or model mid-thread: the next
-- request is re-encoded from these rows for whichever provider is chosen.

CREATE TABLE conversations (
    id             TEXT PRIMARY KEY NOT NULL,
    title          TEXT NOT NULL,
    system_prompt  TEXT,
    -- Current model selection for the next turn. Deliberately not a foreign
    -- key: removing an account must not delete or rewrite conversation history.
    account_id     TEXT,
    model_id       TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_conversations_updated ON conversations(updated_at DESC);

CREATE TABLE conversation_messages (
    id               TEXT PRIMARY KEY NOT NULL,
    conversation_id  TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    seq              INTEGER NOT NULL,
    role             TEXT NOT NULL,              -- user | assistant | tool
    content          TEXT NOT NULL DEFAULT '[]', -- JSON array of neutral content parts
    reply            TEXT,                       -- JSON: which account/model answered, measured usage, cost, latency
    error            TEXT,                       -- JSON: classified failure of this turn; such rows are never sent to a model
    created_at       TEXT NOT NULL,
    UNIQUE (conversation_id, seq)
);
