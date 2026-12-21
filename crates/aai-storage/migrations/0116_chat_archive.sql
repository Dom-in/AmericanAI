-- Conversations a signed-in person put away from their chat list without
-- deleting anything (aai-app src/team_chat/archive.rs). Keyed by the person
-- and the employee, like chat_pins. A newer message than `archived_at`, or
-- an employee who waits for the person, brings the conversation back, so
-- nothing that needs them stays out of sight. A view preference of one
-- person; it says nothing about permissions.
CREATE TABLE chat_archive (
    user_id      TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    employee_id  TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    archived_at  TEXT NOT NULL,
    PRIMARY KEY (user_id, employee_id)
);
CREATE INDEX idx_chat_archive_employee ON chat_archive(employee_id);
