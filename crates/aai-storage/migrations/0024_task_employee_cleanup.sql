-- Erase a single task's or employee's communication and memory rows when that
-- task or employee is deleted.
--
-- 0023 cleans up comms_* (0009) and memories (0008) when a whole company is
-- deleted. Those tables reference tasks and employees by id only, so deleting
-- one task or one employee on its own used to leave its task discussion, its
-- direct conversations, inbox entries, notifications and memories behind.
--
-- The application archives rather than hard-deletes tasks and employees
-- today; their rows only go away with their company (0001 foreign keys). These
-- triggers are defensive, so a future delete (or one issued by hand) cannot
-- orphan the data, whoever issues it. They also fire for rows removed by a
-- foreign-key cascade (subtasks with their parent, everything with its
-- company), where they only repeat part of 0023's work.
--
-- Same mechanism as 0023 (BEFORE DELETE triggers, no table rebuild). Each
-- statement is scoped to exactly the deleted row's id. Deleting comms_channels
-- rows cascades to members, messages (and their index), read state, inbox
-- entries and summaries; deleting memories cascades to versions and vectors.

CREATE TRIGGER tasks_cleanup_comms_memory BEFORE DELETE ON tasks
BEGIN
    -- The task's discussion channel.
    DELETE FROM comms_channels WHERE kind = 'task' AND scope_id = OLD.id;

    -- Owner notifications about the task.
    DELETE FROM notifications WHERE task_id = OLD.id;

    -- Memories scoped to the task.
    DELETE FROM memories WHERE scope_level = 'task' AND scope_id = OLD.id;
END;

CREATE TRIGGER employees_cleanup_comms_memory BEFORE DELETE ON employees
BEGIN
    -- Direct conversations involving the employee.
    DELETE FROM comms_channels
    WHERE kind = 'direct'
      AND (direct_key LIKE 'employee:' || OLD.id || '|%'
           OR direct_key LIKE '%|employee:' || OLD.id);

    -- What the employee holds in channels that survive them.
    DELETE FROM comms_inbox WHERE recipient = 'employee:' || OLD.id;
    DELETE FROM comms_members WHERE participant = 'employee:' || OLD.id;
    DELETE FROM comms_read_state WHERE participant = 'employee:' || OLD.id;
    DELETE FROM comms_presence WHERE employee_id = OLD.id;

    -- Owner notifications about the employee.
    DELETE FROM notifications WHERE employee_id = OLD.id;

    -- The employee's own memories.
    DELETE FROM memories WHERE scope_level = 'employee' AND scope_id = OLD.id;
END;
