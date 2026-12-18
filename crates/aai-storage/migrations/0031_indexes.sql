-- Indexes for a busy workforce (10 companies, 300 employees, 50k tasks,
-- 500k status-history rows, 1M events, 200k messages).
--
-- Only indexes are created or dropped here: no table is rebuilt and no row
-- changes. Each index names the query it serves; crates/aai-storage/tests/
-- query_plans.rs checks those plans so a change to the SQL or to this file
-- that brings back a full scan fails a test.

-- Worker pass: TaskFilter::default().with_status(..) for Assigned,
-- InProgress and Waiting, every tick, across all companies
-- (aai-workforce/src/worker.rs -> aai-tasks/src/repo/task_repo.rs list_at:
-- "... WHERE status IN (?) ORDER BY created_at, id"). No index led with
-- status, so each call scanned and sorted every task.
CREATE INDEX IF NOT EXISTS idx_tasks_status_created ON tasks(status, created_at, id);

-- RunStore::recent: "SELECT .. FROM agent_runs ORDER BY updated_at DESC LIMIT ?"
-- (Agents screen, open-run lists). Was a full scan plus sort of every run.
CREATE INDEX IF NOT EXISTS idx_runs_updated ON agent_runs(updated_at);

-- Analytics overview: "SELECT SUM(to_status = 'failed'), COUNT(*) FROM
-- task_status_history WHERE company_id = ?" had to read every history row
-- of the company from the table. Adding to_status makes the index covering.
-- It keeps (company_id, at) as its prefix, so it replaces the old index for
-- the company/time-range history queries.
CREATE INDEX IF NOT EXISTS idx_task_history_company_at_status
    ON task_status_history(company_id, at, to_status);
DROP INDEX IF EXISTS idx_task_history_company_at;

-- idx_events_kind (kind) is a prefix of idx_analytics_events_kind_at
-- (kind, at), which serves every kind filter at least as well. Dropping it
-- saves one index write on every event appended.
DROP INDEX IF EXISTS idx_events_kind;

-- Analytics activity feed: "... FROM tool_executions x JOIN agent_runs r
-- ON r.id = x.run_id WHERE x.status = 'uncertain'" scanned every tool
-- execution. Partial, so the many finished executions cost nothing.
CREATE INDEX IF NOT EXISTS idx_tool_exec_uncertain
    ON tool_executions(started_at) WHERE status = 'uncertain';

-- comms_inbox.message_id and .channel_id are ON DELETE CASCADE foreign keys
-- with no index of their own (the UNIQUE index leads with recipient), so
-- deleting one message, or one channel, scanned the whole inbox once per
-- deleted message. Also serves "DELETE FROM comms_inbox WHERE message_id = ?"
-- (aai-comms/src/service/messages.rs).
CREATE INDEX IF NOT EXISTS idx_comms_inbox_message ON comms_inbox(message_id);
CREATE INDEX IF NOT EXISTS idx_comms_inbox_channel ON comms_inbox(channel_id);

-- tasks_cleanup_comms_memory runs "DELETE FROM notifications WHERE
-- task_id = OLD.id" for every deleted task (and so for every task of a
-- deleted company); NotificationFilter.task filters the same way.
CREATE INDEX IF NOT EXISTS idx_notifications_task
    ON notifications(task_id) WHERE task_id IS NOT NULL;

-- Notification centre: "... WHERE .. dismissed_at IS NULL ORDER BY
-- (read_at IS NOT NULL), created_at DESC, id DESC LIMIT ? OFFSET ?" sorted
-- every notification ever kept. This index returns them in that order.
CREATE INDEX IF NOT EXISTS idx_notifications_listing
    ON notifications((read_at IS NOT NULL), created_at DESC, id DESC)
    WHERE dismissed_at IS NULL;
