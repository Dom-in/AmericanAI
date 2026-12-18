-- Company isolation and erasure for the id-only subsystems (comms, memory).
--
-- comms_* (0009) and memories (0008) reference organisational entities by id
-- only, without foreign keys, so deleting a company (which cascades to its
-- departments, employees, projects and tasks through 0001's foreign keys)
-- used to leave their channels, messages, inbox entries, presence,
-- notifications and memories behind.
--
-- The cleanup is a trigger rather than new foreign keys: it needs no table
-- rebuild (no data copied, nothing to get wrong on existing databases), it
-- does not constrain how those subsystems insert rows (they keep running
-- without org rows in their own tests), and it also reaches rows that carry
-- no company column at all (direct channels, presence, employee-scoped
-- memories) through the org tables, which still hold the company's
-- employees, tasks, projects and departments while a BEFORE DELETE trigger
-- runs. It fires on every `DELETE FROM companies`, whoever issues it, so the
-- application does not need to remember to call anything.
--
-- Deleting comms_channels rows cascades (0009 foreign keys) to members,
-- messages (and through the FTS trigger to the message index), read state,
-- inbox entries and summaries. Deleting memories cascades to versions and
-- vectors, and the memories_fts_delete trigger erases the indexed text.

-- 1. Backfill: task discussions created without a company (the old
--    `task_channel(task)` path) take the company of their task, so the
--    company boundary on task discussions applies to existing rows too.
UPDATE comms_channels
SET company_id = (SELECT t.company_id FROM tasks t WHERE t.id = comms_channels.scope_id)
WHERE kind = 'task'
  AND company_id IS NULL
  AND EXISTS (SELECT 1 FROM tasks t WHERE t.id = comms_channels.scope_id);

-- 2. Erase a company's communication and memory along with the company.
CREATE TRIGGER companies_cleanup_comms_memory BEFORE DELETE ON companies
BEGIN
    -- Channels recorded under the company (team, department, project,
    -- announcements and task discussions).
    DELETE FROM comms_channels WHERE company_id = OLD.id;

    -- Task discussions of the company's tasks recorded without a company.
    DELETE FROM comms_channels
    WHERE kind = 'task'
      AND scope_id IN (SELECT id FROM tasks WHERE company_id = OLD.id);

    -- Direct conversations involving one of the company's employees.
    DELETE FROM comms_channels
    WHERE kind = 'direct'
      AND EXISTS (
          SELECT 1 FROM employees e
          WHERE e.company_id = OLD.id
            AND (comms_channels.direct_key LIKE 'employee:' || e.id || '|%'
                 OR comms_channels.direct_key LIKE '%|employee:' || e.id)
      );

    -- What the company's employees still hold in channels that survive
    -- (e.g. company-less team channels).
    DELETE FROM comms_inbox
    WHERE recipient IN (SELECT 'employee:' || id FROM employees WHERE company_id = OLD.id);
    DELETE FROM comms_members
    WHERE participant IN (SELECT 'employee:' || id FROM employees WHERE company_id = OLD.id);
    DELETE FROM comms_read_state
    WHERE participant IN (SELECT 'employee:' || id FROM employees WHERE company_id = OLD.id);
    DELETE FROM comms_presence
    WHERE employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id);

    -- Owner notifications about the company or anything in it.
    DELETE FROM notifications
    WHERE company_id = OLD.id
       OR employee_id IN (SELECT id FROM employees WHERE company_id = OLD.id)
       OR task_id IN (SELECT id FROM tasks WHERE company_id = OLD.id)
       OR project_id IN (SELECT id FROM projects WHERE company_id = OLD.id);

    -- Memories scoped to the company or to anything in it.
    DELETE FROM memories
    WHERE (scope_level IN ('company', 'shared') AND scope_id = OLD.id)
       OR (scope_level = 'employee'
           AND scope_id IN (SELECT id FROM employees WHERE company_id = OLD.id))
       OR (scope_level = 'department'
           AND scope_id IN (SELECT id FROM departments WHERE company_id = OLD.id))
       OR (scope_level = 'project'
           AND scope_id IN (SELECT id FROM projects WHERE company_id = OLD.id))
       OR (scope_level = 'task'
           AND scope_id IN (SELECT id FROM tasks WHERE company_id = OLD.id));
END;
