-- Which of a person's messages in the chat became a lesson, so each is
-- offered once. The words of the lesson are in the employee's memory; the
-- message is not copied here.
CREATE TABLE chat_lessons (
    message_id  TEXT PRIMARY KEY NOT NULL REFERENCES comms_messages(id) ON DELETE CASCADE,
    -- Erased with the lesson: the message can then be used again.
    learned_id  TEXT NOT NULL REFERENCES learned_items(id) ON DELETE CASCADE,
    at          TEXT NOT NULL
);
CREATE INDEX idx_chat_lessons_learned ON chat_lessons(learned_id);
