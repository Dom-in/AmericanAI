-- Tasks a linked main computer sent to this one, and what became of each.
-- Nothing runs before the owner of this computer said yes here, or allowed a
-- limited time. The work itself is an ordinary task of a company here.
CREATE TABLE bridge_requests (
    lease_id     TEXT PRIMARY KEY NOT NULL,  -- bridge_held_leases.lease_id
    device_id    TEXT NOT NULL,
    device_name  TEXT NOT NULL,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL,              -- as sent; shown to the owner, never trusted
    state        TEXT NOT NULL,              -- asking | running | done | failed | refused | stopped
    by_allowance INTEGER NOT NULL DEFAULT 0, -- started by "allow for some hours"
    task_id      TEXT,                       -- tasks.id once it was started
    detail       TEXT,                       -- why it ended
    created_at   TEXT NOT NULL,
    decided_at   TEXT,
    ended_at     TEXT
);
CREATE INDEX idx_bridge_requests_state ON bridge_requests(state, created_at);
