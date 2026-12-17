-- Task engine additions (owned by aai-tasks).
-- `status_reason` is a JSON document ({"source": "...", "message": "..."})
-- explaining why a task sits in its current status, e.g. which failed
-- dependency blocks it. NULL when there is nothing to explain.
ALTER TABLE tasks ADD COLUMN status_reason TEXT;

CREATE INDEX idx_tasks_parent ON tasks(parent_id);
CREATE INDEX idx_tasks_department ON tasks(department_id);
