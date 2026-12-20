-- Conversations a signed-in person keeps at the top of their chat list
-- (aai-app src/team_chat/tools.rs). Keyed by the employee, not the channel:
-- a conversation can be pinned before the first message. A pin is a view
-- preference of one person; it says nothing about permissions.
CREATE TABLE chat_pins (
    user_id      TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
    employee_id  TEXT NOT NULL REFERENCES employees(id) ON DELETE CASCADE,
    pinned_at    TEXT NOT NULL,
    PRIMARY KEY (user_id, employee_id)
);
CREATE INDEX idx_chat_pins_employee ON chat_pins(employee_id);
