-- Organisation tasks the owner's installation handed to a paired device over
-- the Bridge (aai-workforce, bridge_work.rs). One row per hand-over: the
-- Bridge task it became, the device, and how it ended. The Bridge's own
-- tables (bridge_tasks, bridge_leases) hold the lease state; this table only
-- links them back to the organisation task.
CREATE TABLE bridge_offloads (
    bridge_task_id TEXT PRIMARY KEY NOT NULL,  -- bridge_tasks.task_id
    task_id        TEXT NOT NULL,              -- tasks.id
    device_id      TEXT NOT NULL,
    device_name    TEXT NOT NULL,
    state          TEXT NOT NULL,              -- running | reviewing | failed | returned | recalled
    detail         TEXT,                       -- why it ended (shown to the owner)
    created_at     TEXT NOT NULL,
    settled_at     TEXT
);
-- A task is with at most one device at a time.
CREATE UNIQUE INDEX idx_bridge_offloads_one_running ON bridge_offloads(task_id) WHERE state = 'running';
CREATE INDEX idx_bridge_offloads_task ON bridge_offloads(task_id, created_at);
