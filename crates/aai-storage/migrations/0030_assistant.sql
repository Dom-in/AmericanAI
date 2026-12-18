-- The main assistant (crate aai-assistant): the owner's conversations with
-- it, the work it delegated to companies and is still following, and the
-- delegations it only proposed (automatic delegation paused, a split over
-- several companies, the hourly limit reached) until the owner confirms.
--
-- Deleting a company removes its delegations and every assistant message
-- about it (company_id foreign keys); the owner's own words stay.

CREATE TABLE assistant_conversations (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE assistant_messages (
    id              TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
    role            TEXT NOT NULL CHECK (role IN ('owner', 'assistant')),
    -- owner | confirmation | report | answer | clarify | proposal | refusal | notice
    kind            TEXT NOT NULL,
    body            TEXT NOT NULL,
    -- JSON array of {kind, id, label}: tasks, projects, planning sessions.
    links           TEXT NOT NULL DEFAULT '[]',
    company_id      TEXT REFERENCES companies(id) ON DELETE CASCADE,
    delegation_id   TEXT,
    proposal_id     TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX idx_assistant_messages_conversation ON assistant_messages(conversation_id, created_at);
CREATE INDEX idx_assistant_messages_owner_recent ON assistant_messages(role, created_at);

CREATE TABLE assistant_delegations (
    id                 TEXT PRIMARY KEY,
    conversation_id    TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
    request_message_id TEXT,
    kind               TEXT NOT NULL CHECK (kind IN ('task', 'question', 'planning')),
    company_id         TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    title              TEXT NOT NULL,
    detail             TEXT NOT NULL,
    task_id            TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    -- planner_sessions(id); no foreign key: the follower handles a missing session.
    plan_session_id    TEXT,
    -- Dedupe key of the last state reported to the owner (`completed`, `waiting:<ts>`, ...).
    last_reported      TEXT,
    -- Final outcome once closed: completed | failed | cancelled | rejected | applied | removed.
    outcome            TEXT,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL,
    closed_at          TEXT
);
CREATE INDEX idx_assistant_delegations_open ON assistant_delegations(closed_at, created_at);
CREATE INDEX idx_assistant_delegations_task ON assistant_delegations(task_id);

CREATE TABLE assistant_proposals (
    id                 TEXT PRIMARY KEY,
    conversation_id    TEXT NOT NULL REFERENCES assistant_conversations(id) ON DELETE CASCADE,
    request_message_id TEXT,
    -- JSON array of validated delegation actions.
    actions            TEXT NOT NULL,
    -- paused | split | rate_limit
    reason             TEXT NOT NULL,
    status             TEXT NOT NULL CHECK (status IN ('open', 'confirmed', 'dismissed')),
    created_at         TEXT NOT NULL,
    decided_at         TEXT
);
CREATE INDEX idx_assistant_proposals_conversation ON assistant_proposals(conversation_id, status);
