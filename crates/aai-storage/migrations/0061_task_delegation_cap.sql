-- Runaway protection for delegation (FG-01, aai-tasks `service/delegation.rs`).
--
-- How many times each task has been passed from one assignee to another by
-- someone other than the owner, and who held it last (kept across unassign,
-- so unassign-then-assign still counts as passing it on).
CREATE TABLE task_delegations (
    task_id          TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    last_assignee_id TEXT,
    redelegations    INTEGER NOT NULL DEFAULT 0 CHECK (redelegations >= 0),
    updated_at       TEXT NOT NULL
);

-- The owner's per-company cap on re-delegations. No row: the built-in default.
CREATE TABLE task_delegation_policy (
    company_id        TEXT PRIMARY KEY NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    max_redelegations INTEGER NOT NULL CHECK (max_redelegations >= 0),
    updated_at        TEXT NOT NULL
);
