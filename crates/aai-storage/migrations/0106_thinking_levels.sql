-- How hard a model thinks (aai-gateway/src/effort.rs, aai-app/src/thinking).

-- The owner's choice for one employee (all their work) or one conversation.
-- No row: nothing is sent and the provider's own default applies.
CREATE TABLE thinking_levels (
    scope       TEXT NOT NULL CHECK (scope IN ('employee', 'conversation')),
    scope_id    TEXT NOT NULL,
    level       TEXT NOT NULL CHECK (level IN ('minimal', 'low', 'medium', 'high', 'xhigh', 'max')),
    updated_by  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (scope, scope_id)
);

CREATE TRIGGER thinking_levels_employee_deleted AFTER DELETE ON employees
BEGIN
    DELETE FROM thinking_levels WHERE scope = 'employee' AND scope_id = OLD.id;
END;

CREATE TRIGGER thinking_levels_conversation_deleted AFTER DELETE ON conversations
BEGIN
    DELETE FROM thinking_levels WHERE scope = 'conversation' AND scope_id = OLD.id;
END;

-- One row per model call that asked for a level: what was asked and what
-- that model was sent. A fallback model may get another level, or none.
CREATE TABLE model_call_effort (
    id           TEXT PRIMARY KEY NOT NULL,
    at           TEXT NOT NULL,
    account_id   TEXT NOT NULL,
    model_id     TEXT NOT NULL,
    employee_id  TEXT,
    task_id      TEXT,
    asked        TEXT NOT NULL,
    -- NULL: the model has no such setting, so nothing was sent.
    used         TEXT
);
CREATE INDEX idx_model_call_effort_employee ON model_call_effort(employee_id, at);
